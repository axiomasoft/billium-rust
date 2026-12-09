mod allocations;
mod commercial_correction;
mod corrections;
pub(super) use commercial_correction::credit_usage;
mod credit_note;
mod intents;
mod invoice;
mod legacy_reallocation;
pub(super) use invoice::money as invoice_money;
pub use legacy_reallocation::{LegacyReallocation, ReadReallocationReceipt};
mod queries;
mod reallocations;
mod settlement_queries;

use std::{future::Future, marker::PhantomData};

use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_ledger::{NoEffectVerifier, RecordObligation};
use billium_platform::{
    AppliedCommand, BusinessRefusal, FinancialCommand, FinancialOperation, JsonObject, OutboxEvent,
    ReceiptResult,
};
use serde::de::DeserializeOwned;
use serde_json::json;

use super::receipt::unavailable;
use crate::TenantTx;

/// Installed receivable command or correction for `PgFinancialRunner`. Bind the host's clock instant for this dispatch.
pub struct ReceivableHandler<C> {
    at: UtcTimestamp,
    closure_verifier: Option<Box<dyn NoEffectVerifier<TenantTx>>>,
    command: PhantomData<fn() -> C>,
}

impl<C> ReceivableHandler<C> {
    /// Use the same observed instant for issue, publication and source evidence.
    pub fn new(at: UtcTimestamp) -> Self {
        Self {
            at,
            closure_verifier: None,
            command: PhantomData,
        }
    }
}

pub(super) trait Mutation: DeserializeOwned + Send + Sync {
    const KIND: &'static str;
    const NEEDS_NO_EFFECT_PROOF: bool = false;
    fn business_ref(&self) -> Result<String, ProblemCode>;
    fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        business_ref: &str,
        at: UtcTimestamp,
    ) -> impl Future<Output = Result<AppliedCommand, ProblemCode>> + Send;
}

impl<C: Mutation> FinancialOperation<TenantTx> for ReceivableHandler<C> {
    const KIND: &'static str = C::KIND;
    const MODULES: &'static [&'static str] = &["platform", "ledger"];

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let input: C = cmd.input().decode()?;
        let reference = input.business_ref()?;
        // Reserve the immutable business identity even across different command keys.
        // On refusal the runner rolls this reservation back with the financial body.
        if !claim_origin(tx, cmd, &reference).await? {
            let (digest, result): (String, String) = sqlx::query_as(
                "SELECT r.digest,r.result FROM billium_ledger_origin b JOIN billium_idempotency_receipt r ON r.id=b.id
                 WHERE b.receipt_ref=$1 AND r.outcome='accepted'")
                .bind(&reference).fetch_one(tx.conn()).await.map_err(unavailable)?;
            if digest != cmd.digest() {
                return Err(ProblemCode::IdempotencyConflict.into());
            }
            let ReceiptResult::Accepted { class, body } =
                ReceiptResult::from_stored(result.as_bytes())?
            else {
                return Err(ProblemCode::LookupUnavailable.into());
            };
            return Ok(AppliedCommand {
                class,
                body,
                events: vec![],
            });
        }
        if C::NEEDS_NO_EFFECT_PROOF {
            let verifier = self
                .closure_verifier
                .as_ref()
                .ok_or(ProblemCode::OperationNotCancellable)?;
            verifier
                .verify(tx, cmd.id(), &cmd.input().decode()?)
                .await?;
        }
        Ok(input.write(tx, cmd, &reference, self.at).await?)
    }

    async fn project(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        applied: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        project_invoice_issue(tx, cmd, &applied.events).await
    }
}

async fn claim_origin(
    tx: &mut TenantTx,
    cmd: &FinancialCommand,
    reference: &str,
) -> Result<bool, ProblemCode> {
    let inserted = sqlx::query(
        "INSERT INTO billium_ledger_origin (id, receipt_ref) VALUES ($1,$2)
            ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,receipt_ref) DO NOTHING",
    )
    .bind(cmd.id().as_str())
    .bind(reference)
    .execute(tx.conn())
    .await
    .map_err(unavailable)?;
    Ok(inserted.rows_affected() == 1)
}

/// Apply a ledger participant under an admitted parent command. A standalone
/// command cannot reuse the same economic identity.
pub(super) async fn write_linked_ledger(
    tx: &mut TenantTx,
    cmd: &FinancialCommand,
    input: &impl Mutation,
    at: UtcTimestamp,
) -> Result<AppliedCommand, ProblemCode> {
    let reference = input.business_ref()?;
    if !claim_origin(tx, cmd, &reference).await? {
        return Err(ProblemCode::IdempotencyConflict);
    }
    input.write(tx, cmd, &reference, at).await
}

pub(super) async fn project_invoice_issue(
    tx: &mut TenantTx,
    cmd: &FinancialCommand,
    events: &[OutboxEvent],
) -> Result<(), ProblemCode> {
    for event in events.iter().filter(|e| e.topic == "invoice.issued.v1") {
        sqlx::query(
            "INSERT INTO billium_invoice_issue_source (id,receipt_id,occurred_at,body)
                VALUES ($1,$2,$3::text::timestamptz,$4)",
        )
        .bind(related_id(cmd, "fct")?.as_str())
        .bind(cmd.id().as_str())
        .bind(event.occurred_at.to_string())
        .bind(event.payload.canonical()?)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
    }
    Ok(())
}

fn related_id(cmd: &FinancialCommand, prefix: &str) -> Result<PrefixedUlid, ProblemCode> {
    PrefixedUlid::parse(&cmd.id().as_str().replacen("cmd", prefix, 1))
        .map_err(|_| ProblemCode::ValidationInvalid)
}

/// Derive a distinct ULID for each child of a multi-part financial command.
pub(super) fn part_id(
    cmd: &FinancialCommand,
    prefix: &str,
    part: i32,
    at: UtcTimestamp,
) -> Result<PrefixedUlid, ProblemCode> {
    use sha2::{Digest, Sha256};
    if part == 0 {
        return related_id(cmd, prefix);
    }
    let hash = Sha256::digest(format!("{}:{prefix}:{part}", cmd.id()));
    let entropy = u64::from_be_bytes(
        hash[..8]
            .try_into()
            .map_err(|_| ProblemCode::ValidationInvalid)?,
    );
    let milliseconds = u64::try_from(at.inner().as_millisecond().max(0))
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    PrefixedUlid::from_parts(
        prefix,
        milliseconds,
        u16::from_be_bytes([hash[8], hash[9]]),
        entropy,
    )
    .map_err(|_| ProblemCode::ValidationInvalid)
}

fn event(
    cmd: &FinancialCommand,
    topic: &str,
    at: UtcTimestamp,
    payload: serde_json::Value,
) -> Result<OutboxEvent, ProblemCode> {
    Ok(OutboxEvent {
        id: related_id(cmd, "evt")?,
        topic: topic.into(),
        occurred_at: at,
        payload: JsonObject::encode(&payload)?,
    })
}

pub(super) fn write_error(error: sqlx::Error) -> ProblemCode {
    match error.as_database_error().and_then(|e| e.code()).as_deref() {
        Some("23505") => ProblemCode::IdempotencyConflict,
        Some("23514") => ProblemCode::ValidationInvalid,
        _ => unavailable(error),
    }
}

// A composed financial command owns the receipt and reserves the obligation basis.
pub(super) async fn record_occurrence_obligation(
    tx: &mut TenantTx,
    cmd: &FinancialCommand,
    obligation: RecordObligation,
    at: UtcTimestamp,
    event_part: i32,
) -> Result<OutboxEvent, ProblemCode> {
    obligation.validate()?;
    let id = PrefixedUlid::parse_with_prefix("obl", &obligation.obligation_ref)
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let mut publication = insert_obligation(&obligation, tx, &id, cmd, at).await?;
    publication.id = part_id(cmd, "evt", event_part, at)?;
    Ok(publication)
}

impl Mutation for RecordObligation {
    const KIND: &'static str = "ledger.obligation";
    fn business_ref(&self) -> Result<String, ProblemCode> {
        self.validate()?;
        Ok(format!("obligation:{}", self.basis_ref))
    }
    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let publication = insert_obligation(self, tx, &related_id(cmd, "obl")?, cmd, at).await?;
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(
                &json!({"receipt_ref":reference, "obligation_ref":self.obligation_ref, "revision":1}),
            )?,
            events: vec![publication],
        })
    }
}

async fn insert_obligation(
    obligation: &RecordObligation,
    tx: &mut TenantTx,
    id: &PrefixedUlid,
    cmd: &FinancialCommand,
    at: UtcTimestamp,
) -> Result<OutboxEvent, ProblemCode> {
    let policy = obligation.due_policy.as_ref();
    let evidence = policy
        .map(JsonObject::encode)
        .transpose()?
        .map(|p| p.canonical())
        .transpose()?;
    sqlx::query("INSERT INTO billium_obligation (id, billing_account_ref, obligation_ref, basis_ref,
            customer_ref, component_ref, terms_digest, price_version_ref, tax_snapshot_ref, currency, amount_due_minor,
            due_policy, due_at, collection_eligible_at)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13::text::timestamptz,$14::text::timestamptz)")
            .bind(id.as_str()).bind(&obligation.billing_account_ref)
            .bind(&obligation.obligation_ref).bind(&obligation.basis_ref).bind(&obligation.customer_ref).bind(&obligation.component_ref)
            .bind(&obligation.terms_digest).bind(&obligation.price_version_ref).bind(&obligation.tax_snapshot_ref)
            .bind(obligation.money.currency.as_str()).bind(obligation.money.minor).bind(evidence)
            .bind(policy.and_then(|p| p.due_at).map(|t| t.to_string()))
            .bind(policy.and_then(|p| p.collection_eligible_at).map(|t| t.to_string()))
            .execute(tx.conn()).await.map_err(write_error)?;
    event(
        cmd,
        "obligation.created.v1",
        at,
        json!({"obligation_ref":obligation.obligation_ref,
                "billing_account_ref":obligation.billing_account_ref,"amount_minor":obligation.money.minor.to_string(),
                "currency":obligation.money.currency,"revision":1}),
    )
}
