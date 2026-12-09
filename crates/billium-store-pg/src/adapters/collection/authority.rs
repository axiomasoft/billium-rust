use billium_collection::{
    AuthorizeCollection, CollectionAuthorization, ConsentBinding, ConsentKey, HostConsentAuthority,
    SOURCE_CONTEXT,
};
use billium_core::{DecimalId, Money, ProblemCode, UtcTimestamp};
use billium_execution::PaymentIntent;
use billium_ledger::DeclareSettlementIntent;
use billium_platform::{AppliedCommand, FinancialCommand, JsonObject};

use super::{
    super::{
        control_receipt::{applied, with_prefix},
        receivables::write_linked_ledger,
    },
    Mutation, Operation, TenantTx,
    consent::{Guard, lock_guard, read_binding},
    transaction_time, unavailable,
};

pub(super) async fn active_binding(
    tx: &mut TenantTx,
    namespace: &str,
    key: &ConsentKey,
    host: Option<&HostConsentAuthority>,
) -> Result<(ConsentBinding, Guard), ProblemCode> {
    let guard = lock_guard(tx, &key.consent_ref)
        .await?
        .ok_or(ProblemCode::ReferenceUnknown)?;
    let binding = read_binding(tx, namespace, &key.consent_ref, guard.active_version).await?;
    if &binding.key != key {
        return Err(ProblemCode::AuthDenied);
    }
    guard.check(key)?;
    if let Some(host) = host {
        host.verify(key, guard.fence())?;
    }
    Ok((binding, guard))
}

pub(super) async fn collectible_balance(
    tx: &mut TenantTx,
    binding: &ConsentBinding,
    obligation: &str,
    request: Money,
    now: UtcTimestamp,
) -> Result<i64, ProblemCode> {
    let (id, currency): (String, String) = sqlx::query_as(
        "SELECT id,currency FROM billium_obligation
         WHERE obligation_ref=$1 AND billing_account_ref=$2 AND customer_ref=$3 FOR UPDATE",
    )
    .bind(obligation)
    .bind(&binding.key.billing_account_ref)
    .bind(&binding.customer_ref)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::ReferenceUnknown)?;
    if currency != request.currency.as_str() {
        return Err(ProblemCode::MoneyCurrencyMismatch);
    }
    open_collectible(tx, &id, now).await
}

pub(super) async fn open_collectible(
    tx: &mut TenantTx,
    id: &str,
    now: UtcTimestamp,
) -> Result<i64, ProblemCode> {
    // A refund reversal must not re-open collectible debt by itself.
    sqlx::query_scalar(
        "SELECT CASE WHEN collection_eligible_at > $2::text::timestamptz THEN 0
            ELSE greatest(0, open_minor::numeric - coalesce((
                SELECT sum(reversed_minor-placed_minor) FROM billium_allocation
                WHERE obligation_id=$1 AND cause='refund'
            ),0))::bigint END
         FROM billium_obligation WHERE id=$1",
    )
    .bind(id)
    .bind(now.to_string())
    .fetch_one(tx.conn())
    .await
    .map_err(unavailable)
}

impl Mutation for AuthorizeCollection {
    const KIND: &'static str = "collection.authorize.v1";

    async fn apply(
        self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        op: &Operation<'_, Self>,
    ) -> Result<AppliedCommand, ProblemCode> {
        let (binding, guard) = active_binding(
            tx,
            &op.ctx.namespace,
            &self.key,
            Some(op.host.as_ref().map_err(|p| *p)?),
        )
        .await?;
        let now = transaction_time(tx).await?;
        let open =
            collectible_balance(tx, &binding, &self.obligation_ref, self.requested, now).await?;
        let intent = PaymentIntent {
            source_context: SOURCE_CONTEXT.into(),
            intent_ref: self.intent_ref,
            operation_ref: self.operation_ref,
            merchant_revision_ref: binding.merchant_revision_ref.clone(),
            money: Money::new(open.min(self.requested.minor), self.requested.currency),
        };
        if open <= 0 {
            return Err(ProblemCode::OperationFinancialHold);
        }
        intent.validate()?;

        let (pending, committed): (bool, i64) = sqlx::query_as(
            "SELECT coalesce(bool_or(a.obligation_ref=$1 AND s.status='open'),false),
                    least(9223372036854775807, coalesce(sum(a.amount_minor) FILTER (
                      WHERE a.consent_ref=$2 AND a.currency=$3
                        AND date_trunc('month',a.issued_at,'UTC')=date_trunc('month',$4::text::timestamptz,'UTC')
                    ),0))::bigint
             FROM billium_collection_authorization a
             JOIN billium_settlement_intent s ON s.business_intent_ref=a.intent_ref
             JOIN billium_collection_consent_guard g ON g.consent_ref=a.consent_ref
             LEFT JOIN billium_collection_dispatch_permit p ON p.authorization_ref=a.id
             LEFT JOIN billium_execution_attempt e ON e.namespace=a.namespace AND e.operation_ref=a.operation_ref
             WHERE (a.obligation_ref=$1 OR a.consent_ref=$2)
               AND s.status <> 'closed_no_effect'
               AND e.outcome IS DISTINCT FROM 'declined'
               AND NOT (e.action IS NOT DISTINCT FROM 'cancel' AND e.outcome IS NOT DISTINCT FROM 'confirmed')
               AND (p.id IS NOT NULL OR (NOT g.tombstoned AND g.revision=a.guard_revision))",
        ).bind(&self.obligation_ref).bind(&self.key.consent_ref)
            .bind(self.requested.currency.as_str()).bind(now.to_string())
            .fetch_one(tx.conn()).await.map_err(unavailable)?;
        if pending {
            return Err(ProblemCode::OperationFinancialHold);
        }
        binding.permits(self.purpose, intent.money, committed, now)?;

        let settlement = DeclareSettlementIntent {
            billing_account_ref: self.key.billing_account_ref.clone(),
            business_intent_ref: intent.intent_ref.clone(),
            currency: intent.money.currency,
            obligation_refs: vec![self.obligation_ref.clone()],
            policy_version: "pro_rata_open/1".into(),
        };
        write_linked_ledger(tx, cmd, &settlement, op.at).await?;
        let session = op
            .ctx
            .financial
            .session
            .as_ref()
            .ok_or(ProblemCode::RecoveryRequired)?;
        let auth = CollectionAuthorization {
            id: with_prefix(cmd.id(), "cau")?,
            key: self.key,
            obligation_ref: self.obligation_ref,
            purpose: self.purpose,
            intent,
            guard_revision: DecimalId::new(guard.revision)
                .map_err(|_| ProblemCode::LookupUnavailable)?,
            session_epoch: DecimalId::new(session.epoch)
                .map_err(|_| ProblemCode::LookupUnavailable)?,
        };
        let body = JsonObject::encode(&auth)?;
        let n = sqlx::query(
            "INSERT INTO billium_collection_authorization
                (id,namespace,consent_ref,obligation_ref,intent_ref,operation_ref,guard_revision,issued_at,currency,amount_minor,body)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8::text::timestamptz,$9,$10,$11) ON CONFLICT DO NOTHING",
        ).bind(auth.id.as_str()).bind(&op.ctx.namespace).bind(&auth.key.consent_ref).bind(&auth.obligation_ref)
            .bind(&auth.intent.intent_ref).bind(&auth.intent.operation_ref).bind(guard.revision)
            .bind(now.to_string()).bind(auth.intent.money.currency.as_str()).bind(auth.intent.money.minor)
            .bind(body.canonical()?).execute(tx.conn()).await.map_err(unavailable)?;
        if n.rows_affected() != 1 {
            return Err(ProblemCode::IdempotencyConflict);
        }
        applied(cmd, "collection.authorized.v1", body, op.at, true)
    }
}
