use super::*;
use billium_core::{Money, UtcTimestamp};
use billium_execution::{
    ExecutionCommand, FiscalActualEffect, FiscalCommand, FiscalIntent, FiscalOperation,
    FiscalOutcome, FiscalPolicy, FiscalRoute, Reservation, fiscal_reference,
};
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
    OperationClass, valid_reference,
};
use billium_ports::CommandBus;
use serde_json::json;

impl CommandBus<ExecutionCommand<FiscalCommand>> for PgFiscal {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        command: ExecutionCommand<FiscalCommand>,
    ) -> PortFuture<'a, Self::Receipt> {
        Box::pin(async move {
            if matches!(
                command.input,
                FiscalCommand::Configure(_) | FiscalCommand::Correct(_) | FiscalCommand::Project(_)
            ) && !ctx.manage
            {
                return Err(ProblemCode::AuthDenied.into());
            }
            let (_, installation, _, _) = ctx.financial.scope.parts();
            let (cmd, key) = prepare(
                command.id,
                &[installation, &ctx.namespace],
                key,
                &command.input,
            )?;
            PgFinancialRunner::new(
                self.store.clone(),
                Local {
                    ctx,
                    at: command.at,
                },
            )
            .dispatch(&ctx.financial, &key, cmd)
            .await
        })
    }
}

struct Local<'a> {
    ctx: &'a ExecutionContext,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for Local<'_> {
    const KIND: &'static str = "execution.fiscal.command.v1";
    const MODULES: &'static [&'static str] = MODULES;
    const CLASS: OperationClass = OperationClass::FrozenIntentCompletion;

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let namespace = &self.ctx.namespace;
        let (class, body, changed) = match cmd.input().decode()? {
            FiscalCommand::Configure(policy) => {
                let changed = configure(tx, namespace, cmd, &policy).await?;
                (
                    "billium.fiscal.policy.v1",
                    JsonObject::encode(&policy)?,
                    changed,
                )
            }
            FiscalCommand::Prepare(attempt) => {
                let Some(effect) = actual_effect(tx, namespace, &attempt).await? else {
                    return Ok(applied(
                        cmd,
                        "execution.fiscal.no_effect.v1",
                        JsonObject::encode(&json!({"intent":null}))?,
                        self.at,
                        false,
                    )?);
                };
                if let Some(existing) = by_effect(tx, namespace, &attempt, 0).await? {
                    (
                        "execution.fiscal_prepare_intent",
                        JsonObject::encode(&existing.intent)?,
                        false,
                    )
                } else if let Some(policy) = active_policy(tx, namespace, &effect).await?
                    && policy.route.binding().is_some()
                {
                    let intent = FiscalIntent {
                        id: with_prefix(cmd.id(), "fis")?,
                        intent_ref: String::new(),
                        external_id: String::new(),
                        receipt_kind: effect.operation.receipt_kind(),
                        money: effect.money,
                        effect,
                        policy,
                        correction_revision: 0,
                        parent_ref: None,
                        correction_reason: None,
                    };
                    let (intent, changed) = self.insert_intent(tx, intent).await?;
                    (
                        "execution.fiscal_prepare_intent",
                        JsonObject::encode(&intent)?,
                        changed,
                    )
                } else {
                    (
                        "execution.fiscal.no_policy.v1",
                        JsonObject::encode(&json!({"intent":null}))?,
                        false,
                    )
                }
            }
            FiscalCommand::Correct(request) => {
                let original = read(tx, namespace, &request.parent_ref, true)
                    .await?
                    .ok_or(ProblemCode::ReferenceUnknown)?;
                if !matches!(original.outcome, FiscalOutcome::Registered { .. })
                    || original.intent.correction_revision != 0
                    || request.revision == 0
                    || request.money.minor <= 0
                    || !valid_reference(&request.reason)
                {
                    return Err(ProblemCode::ValidationInvalid.into());
                }
                let mut intent = original.intent;
                if request.money.currency != intent.money.currency {
                    return Err(ProblemCode::MoneyCurrencyMismatch.into());
                }
                intent.parent_ref = Some(intent.id);
                intent.id = with_prefix(cmd.id(), "fis")?;
                intent.receipt_kind = intent.receipt_kind.correction();
                intent.money = request.money;
                intent.correction_revision = request.revision;
                intent.correction_reason = Some(request.reason);
                let (intent, changed) = self.insert_intent(tx, intent).await?;
                (
                    "execution.fiscal_create_correction",
                    JsonObject::encode(&intent)?,
                    changed,
                )
            }
            FiscalCommand::Project(evidence) => {
                let effect = actual_effect(tx, namespace, &evidence.attempt_ref)
                    .await?
                    .ok_or(ProblemCode::ReferenceUnknown)?;
                if effect.money != evidence.money
                    || !valid_reference(&evidence.receipt_ref)
                    || !valid_reference(&evidence.evidence_ref)
                {
                    return Err(ProblemCode::ObservationConflict.into());
                }
                if !active_policy(tx, namespace, &effect)
                    .await?
                    .is_some_and(|policy| policy.route == FiscalRoute::ProjectionOnly)
                {
                    return Err(ProblemCode::CapabilityUnsupported.into());
                }
                let body = JsonObject::encode(&json!({
                    "effect": effect, "sourceAuthority": "embedded-commerz", "outcome": evidence
                }))?;
                let changed = sqlx::query("INSERT INTO billium_fiscal_projection (id,namespace,attempt_ref,body)
                    VALUES ($1,$2,$3,$4) ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,namespace,attempt_ref) DO NOTHING")
                    .bind(with_prefix(cmd.id(), "fpr")?.as_str()).bind(namespace)
                    .bind(evidence.attempt_ref.as_str()).bind(body.canonical()?)
                    .execute(tx.conn()).await.map_err(unavailable)?.rows_affected() == 1;
                if !changed {
                    let existing: String = sqlx::query_scalar("SELECT body FROM billium_fiscal_projection WHERE namespace=$1 AND attempt_ref=$2")
                        .bind(namespace).bind(evidence.attempt_ref.as_str())
                        .fetch_one(tx.conn()).await.map_err(unavailable)?;
                    if JsonObject::parse(existing.as_bytes())? != body {
                        return Err(ProblemCode::ObservationConflict.into());
                    }
                }
                ("billium.fiscal.projection.v1", body, changed)
            }
        };
        Ok(applied(cmd, class, body, self.at, changed)?)
    }

    async fn project(
        &self,
        _: &mut TenantTx,
        _: &FinancialCommand,
        _: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        Ok(())
    }
}

impl Local<'_> {
    async fn insert_intent(
        &self,
        tx: &mut TenantTx,
        mut intent: FiscalIntent,
    ) -> Result<(FiscalIntent, bool), ProblemCode> {
        let (_, installation, seller, environment) = self.ctx.financial.scope.parts();
        let scope = (installation, seller, environment);
        let effect = &intent.effect;
        let kind = intent.receipt_kind;
        let revision = intent.correction_revision;
        intent.external_id =
            fiscal_reference(true, scope, &effect.economic_effect_ref, kind, revision)?;
        intent.intent_ref =
            fiscal_reference(false, scope, &effect.economic_effect_ref, kind, revision)?;
        let namespace = &self.ctx.namespace;
        let changed = sqlx::query("INSERT INTO billium_fiscal_intent (id,namespace,attempt_ref,correction_revision,external_id,body)
            VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,namespace,attempt_ref,correction_revision) DO NOTHING")
            .bind(intent.id.as_str()).bind(namespace).bind(effect.attempt_ref.as_str()).bind(i64::from(revision))
            .bind(&intent.external_id).bind(JsonObject::encode(&intent)?.canonical()?)
            .execute(tx.conn()).await.map_err(unavailable)?.rows_affected() == 1;
        if changed {
            return Ok((intent, true));
        }
        let existing = by_effect(tx, namespace, &effect.attempt_ref, revision)
            .await?
            .ok_or(ProblemCode::LookupUnavailable)?
            .intent;
        if existing.money != intent.money
            || existing.correction_reason != intent.correction_reason
            || existing.parent_ref != intent.parent_ref
        {
            return Err(ProblemCode::IdempotencyConflict);
        }
        Ok((existing, false))
    }
}

async fn by_effect(
    tx: &mut TenantTx,
    namespace: &str,
    attempt: &PrefixedUlid,
    revision: u32,
) -> Result<Option<FiscalIntentView>, ProblemCode> {
    sqlx::query_as("SELECT body,outcome FROM billium_fiscal_intent WHERE namespace=$1 AND attempt_ref=$2 AND correction_revision=$3")
        .bind(namespace).bind(attempt.as_str()).bind(i64::from(revision))
        .fetch_optional(tx.conn()).await.map_err(unavailable)?.map(view).transpose()
}

fn operation_name(operation: FiscalOperation) -> &'static str {
    match operation {
        FiscalOperation::Charge => "charge",
        FiscalOperation::Capture => "capture",
        FiscalOperation::Refund => "refund",
    }
}

async fn configure(
    tx: &mut TenantTx,
    namespace: &str,
    cmd: &FinancialCommand,
    policy: &FiscalPolicy,
) -> Result<bool, ProblemCode> {
    policy.validate()?;
    let operation = operation_name(policy.operation);
    let body = JsonObject::encode(policy)?.canonical()?;
    let changed = sqlx::query("INSERT INTO billium_fiscal_policy (id,namespace,execution_profile,operation_kind,policy_version,body)
        VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT
        (tenant_id,installation_ref,seller_ref,environment,namespace,execution_profile,operation_kind,policy_version) DO NOTHING")
        .bind(with_prefix(cmd.id(), "fpl")?.as_str()).bind(namespace).bind(&policy.execution_profile)
        .bind(operation).bind(i64::from(policy.version)).bind(&body)
        .execute(tx.conn()).await.map_err(unavailable)?.rows_affected() == 1;
    if !changed {
        let existing: String = sqlx::query_scalar("SELECT body FROM billium_fiscal_policy
            WHERE namespace=$1 AND execution_profile=$2 AND operation_kind=$3 AND policy_version=$4")
            .bind(namespace).bind(&policy.execution_profile).bind(operation).bind(i64::from(policy.version))
            .fetch_one(tx.conn()).await.map_err(unavailable)?;
        if existing != body {
            return Err(ProblemCode::IdempotencyConflict);
        }
    }
    Ok(changed)
}

async fn active_policy(
    tx: &mut TenantTx,
    namespace: &str,
    effect: &FiscalActualEffect,
) -> Result<Option<FiscalPolicy>, ProblemCode> {
    sqlx::query_scalar::<_, String>("SELECT body FROM billium_fiscal_policy
        WHERE namespace=$1 AND execution_profile=$2 AND operation_kind=$3 ORDER BY policy_version DESC LIMIT 1")
        .bind(namespace).bind(&effect.execution_profile).bind(operation_name(effect.operation))
        .fetch_optional(tx.conn()).await.map_err(unavailable)?
        .map(|body| JsonObject::parse(body.as_bytes())?.decode()).transpose()
}

async fn actual_effect(
    tx: &mut TenantTx,
    namespace: &str,
    attempt: &PrefixedUlid,
) -> Result<Option<FiscalActualEffect>, ProblemCode> {
    let (reservation, operation_ref, action, outcome, actual_minor, evidence_ref, evidence_currency):
        (String, String, String, Option<String>, i64, String, Option<String>) =
        sqlx::query_as("SELECT r.body,a.operation_ref,a.action,a.outcome,
            COALESCE(c.actual_minor,a.requested_minor),COALESCE(c.evidence_ref,a.id),c.currency
            FROM billium_execution_attempt a JOIN billium_execution_reservation r ON r.id=a.reservation_ref
            LEFT JOIN billium_execution_cash_effect c ON c.attempt_ref=a.id AND c.namespace=a.namespace
            WHERE a.namespace=$1 AND a.id=$2")
            .bind(namespace).bind(attempt.as_str()).fetch_optional(tx.conn()).await.map_err(unavailable)?
            .ok_or(ProblemCode::ReferenceUnknown)?;
    let action =
        serde_json::from_value(json!(action)).map_err(|_| ProblemCode::LookupUnavailable)?;
    let Some(operation) = FiscalOperation::from_payment(action) else {
        return Ok(None);
    };
    match outcome.as_deref() {
        Some("confirmed") => (),
        Some("declined") => return Ok(None),
        _ => return Err(ProblemCode::RecoveryRequired),
    }
    let root: Reservation = JsonObject::parse(reservation.as_bytes())?.decode()?;
    let merchant = root.admission.merchant;
    let currency = root.intent.money.currency;
    if evidence_currency
        .as_deref()
        .is_some_and(|value| value != currency.as_str())
    {
        return Err(ProblemCode::MoneyCurrencyMismatch);
    }
    Ok(Some(FiscalActualEffect {
        attempt_ref: attempt.clone(),
        economic_effect_ref: attempt.clone(),
        execution_profile: merchant.route.executor_ref,
        root_operation_ref: root.intent.operation_ref,
        operation_ref,
        operation,
        money: Money::new(actual_minor, currency),
        merchant_revision_ref: merchant.revision_ref,
        evidence_ref: PrefixedUlid::parse(&evidence_ref)
            .map_err(|_| ProblemCode::LookupUnavailable)?,
    }))
}
