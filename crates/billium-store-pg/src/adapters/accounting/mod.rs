//! Transactional producer for the seller's enabled accounting export.
mod backfill;
mod balance;
mod cursors;
mod ledger;
mod payments;

use super::receipt::unavailable;
use crate::{TenantScope, TenantTx};
use billium_core::{Money, MoneyWire, PrefixedUlid, ProblemCode};
use billium_finbridge::FactProjector;
use billium_platform::{JsonObject, OutboxEvent};
use serde_json::{Value, json};

pub(super) struct AccountingExport {
    pub(super) scope: TenantScope,
    tax: JsonObject,
    projector: FactProjector,
}

// Source coordinates come from the posted journal or authenticated provider effect.
struct Source {
    kind: &'static str,
    aggregate: String,
    revision: i64,
    buyer: String,
    money: Money,
    original: Option<String>,
    metadata: Value,
}

impl AccountingExport {
    pub(super) fn new(scope: TenantScope, tax: JsonObject) -> Result<Self, ProblemCode> {
        Ok(Self {
            scope,
            tax,
            projector: FactProjector::new().map_err(|_| ProblemCode::SchemaUnsupported)?,
        })
    }

    pub(super) async fn publish(
        &self,
        tx: &mut TenantTx,
        receipt: &PrefixedUlid,
        event: &OutboxEvent,
    ) -> Result<(), ProblemCode> {
        let sources = match event.topic.as_str() {
            "invoice.issued.v1"
            | "credit_note.issued.v1"
            | "write_off.recorded.v1"
            | "allocation.applied.v1" => ledger::sources(tx, receipt, event).await?,
            "payment.observation.v1" | "discrepancy.recorded.v1" => {
                payments::posted(tx, receipt, event)
                    .await?
                    .into_iter()
                    .collect()
            }
            "exposure.over_refund.v1" | "exposure.over_capture.v1" | "exposure.discrepancy.v1" => {
                payments::exposure(event)?.into_iter().collect()
            }
            "payment.effect.outcome.v1" | "payment.captured.v1" | "refund.succeeded.v1" => {
                payments::actual(event)?.into_iter().collect()
            }
            _ => return Ok(()),
        };
        if sources.is_empty() {
            return Ok(());
        }

        // Serialize cursor assignment until commit. A reader can never advance past
        // an earlier cursor belonging to a still-uncommitted command.
        let scope_key = json!(self.scope.parts()).to_string();
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 26))")
            .bind(scope_key)
            .execute(tx.conn())
            .await
            .map_err(unavailable)?;
        let mut cursor: i64 =
            sqlx::query_scalar("SELECT coalesce(max(cursor_seq),0) FROM billium_accounting_fact")
                .fetch_one(tx.conn())
                .await
                .map_err(unavailable)?;
        for source in sources {
            let next = cursor
                .checked_add(1)
                .ok_or(ProblemCode::ValidationInvalid)?;
            if self.insert(tx, receipt, event, &source, next).await? {
                cursor = next;
            }
        }
        Ok(())
    }

    async fn insert(
        &self,
        tx: &mut TenantTx,
        receipt: &PrefixedUlid,
        event: &OutboxEvent,
        source: &Source,
        cursor: i64,
    ) -> Result<bool, ProblemCode> {
        let at = event.occurred_at.to_string();
        let mut draft = json!({
            "specRevision":"2027-01","installationRef":self.scope.installation,"environment":self.scope.environment,
            "sellerRef":self.scope.seller,"buyerPartyRef":source.buyer,"cursorSeq":cursor.to_string(),
            "factType":source.kind,"aggregateRef":source.aggregate,"revision":source.revision,
            "occurredAt":at,"economicDate":&at[..10],"money":MoneyWire(source.money),
            "taxContext":self.tax,"originalFactRef":source.original
        });
        for key in [
            "taxContext",
            "settlementChannel",
            "servicePeriod",
            "revenueRecognitionPolicy",
            "economicDate",
            "contractRef",
            "billiumLegalDocId",
            "advancePaymentRefs",
            "settledAdvanceRefs",
        ] {
            if let Some(value) = source.metadata.get(key) {
                draft[key] = value.clone();
            }
        }
        let fact = self
            .projector
            .project(draft.to_string().as_bytes())
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        let ms = event.occurred_at.inner().as_millisecond().max(0) as u64;
        let id = PrefixedUlid::from_parts("fct", ms, 0, cursor as u64)
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        let inserted = sqlx::query("INSERT INTO billium_accounting_fact
            (id,receipt_id,event_id,cursor_seq,fact_type,aggregate_ref,source_fact_ref,original_fact_ref,digest,economic_sha256,envelope)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
            ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,source_fact_ref) DO NOTHING")
            .bind(id.as_str()).bind(receipt.as_str()).bind(event.id.as_str()).bind(cursor)
            .bind(source.kind).bind(&source.aggregate).bind(fact.source_fact_ref()).bind(&source.original)
            .bind(fact.digest()).bind(fact.economic_content_sha256()).bind(fact.canonical_bytes())
            .execute(tx.conn()).await.map_err(unavailable)?.rows_affected() == 1;
        if inserted {
            balance::record(tx, cursor, fact.fact_type(), source.money).await?;
        } else {
            let economic: String = sqlx::query_scalar(
                "SELECT economic_sha256 FROM billium_accounting_fact WHERE source_fact_ref=$1",
            )
            .bind(fact.source_fact_ref())
            .fetch_one(tx.conn())
            .await
            .map_err(unavailable)?;
            if economic != fact.economic_content_sha256() {
                return Err(ProblemCode::IdempotencyConflict);
            }
        }
        Ok(inserted)
    }
}

fn field<'a>(body: &'a Value, key: &str) -> Result<&'a str, ProblemCode> {
    body[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(ProblemCode::ValidationInvalid)
}

fn minor(body: &Value, key: &str) -> Result<i64, ProblemCode> {
    field(body, key)?
        .parse()
        .map_err(|_| ProblemCode::ValidationInvalid)
}

async fn original(
    tx: &mut TenantTx,
    aggregate: &str,
    kinds: &[&str],
) -> Result<String, ProblemCode> {
    sqlx::query_scalar("SELECT source_fact_ref FROM billium_accounting_fact WHERE aggregate_ref=$1 AND fact_type=ANY($2) ORDER BY cursor_seq LIMIT 1")
        .bind(aggregate).bind(kinds).fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::RecoveryRequired)
}
