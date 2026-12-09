use billium_core::{PrefixedUlid, ProblemCode};
use billium_platform::{CommandReceipt, FinancialCommand, OpaqueReceipt, ReceiptResult};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use sqlx::{Row, postgres::PgRow};

use super::query::problem;
use crate::{PgStore, TenantScope, TenantTx};

pub(super) fn unavailable(_: sqlx::Error) -> ProblemCode {
    ProblemCode::LookupUnavailable
}

fn decode(row: PgRow, replayed: bool) -> Result<CommandReceipt, ProblemCode> {
    let id: &str = row.try_get("id").map_err(unavailable)?;
    let result: &str = row.try_get("result").map_err(unavailable)?;
    Ok(CommandReceipt {
        id: PrefixedUlid::parse_with_prefix("cmd", id)
            .map_err(|_| ProblemCode::LookupUnavailable)?,
        result: ReceiptResult::from_stored(result.as_bytes())?,
        replayed,
    })
}

pub(super) async fn claim(
    tx: &mut TenantTx,
    kind: &str,
    key: &str,
    command: &FinancialCommand,
) -> Result<Option<CommandReceipt>, ProblemCode> {
    let previous: String = sqlx::query_scalar("SELECT current_setting('lock_timeout')")
        .fetch_one(tx.conn())
        .await
        .map_err(unavailable)?;
    sqlx::query("SET LOCAL lock_timeout = '2s'")
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
    let inserted = sqlx::query("INSERT INTO billium_idempotency_receipt (id, command_kind, command_key, digest)
        VALUES ($1, $2, $3, $4) ON CONFLICT (tenant_id, seller_ref, environment, command_kind, command_key)
        DO NOTHING")
        .bind(command.id().as_str()).bind(kind).bind(key).bind(command.digest())
        .execute(tx.conn()).await.map_err(|e| {
            if e.as_database_error().and_then(|d| d.code()).as_deref() == Some("55P03") {
                ProblemCode::IdempotencyInFlight
            } else { unavailable(e) }
        })?;
    sqlx::query("SELECT set_config('lock_timeout', $1, true)")
        .bind(previous)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
    if inserted.rows_affected() == 1 {
        return Ok(None);
    }
    // A separate READ COMMITTED statement sees the winner of the unique-index race.
    let row = sqlx::query("SELECT id, digest, result FROM billium_idempotency_receipt WHERE command_kind = $1 AND command_key = $2")
        .bind(kind).bind(key).fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::IdempotencyConflict)?;
    if row.try_get::<&str, _>("digest").map_err(unavailable)? != command.digest() {
        return Err(ProblemCode::IdempotencyConflict);
    }
    decode(row, true).map(Some)
}

pub(super) async fn completed_by_key(
    tx: &mut TenantTx,
    kind: &str,
    key: &str,
) -> Result<Option<CommandReceipt>, ProblemCode> {
    sqlx::query(
        "SELECT id,result FROM billium_idempotency_receipt
        WHERE command_kind=$1 AND command_key=$2 AND outcome<>'in_progress'",
    )
    .bind(kind)
    .bind(key)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .map(|row| decode(row, true))
    .transpose()
}

pub(super) async fn complete(
    tx: &mut TenantTx,
    command: &FinancialCommand,
    result: &ReceiptResult,
    epoch: Option<i64>,
) -> Result<(), ProblemCode> {
    let (outcome, session_epoch) = match result {
        ReceiptResult::Accepted { .. } => ("accepted", epoch),
        ReceiptResult::Refused(_) => ("refused", None),
    };
    let bytes = result.canonical()?;
    if bytes.len() > 65536 {
        return Err(ProblemCode::ValidationInvalid);
    }
    let count = sqlx::query(
        "UPDATE billium_idempotency_receipt SET outcome=$2, result=$3, session_epoch=$4,
        completed_at=clock_timestamp() WHERE id=$1 AND outcome='in_progress'",
    )
    .bind(command.id().as_str())
    .bind(outcome)
    .bind(bytes)
    .bind(session_epoch)
    .execute(tx.conn())
    .await
    .map_err(unavailable)?
    .rows_affected();
    if count != 1 {
        return Err(ProblemCode::LookupUnavailable);
    }
    Ok(())
}

impl SemanticQuery<OpaqueReceipt> for PgStore {
    type Context = TenantScope;
    type Output = Option<CommandReceipt>;

    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        query: OpaqueReceipt,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let (class, reference) = query.parts();
            let row = sqlx::query(
                "SELECT r.id, r.result FROM billium_opaque_receipt_lookup l
                JOIN billium_idempotency_receipt r ON r.id = l.receipt_id
                WHERE l.receipt_class = $1 AND l.receipt_ref = $2 AND r.outcome = 'accepted'
                AND r.result::jsonb->>'class' = $1 AND r.result::jsonb#>>'{body,receiptRef}' = $2
                ORDER BY r.created_at, r.id LIMIT 1",
            )
            .bind(class)
            .bind(reference)
            .fetch_optional(tx.conn())
            .await
            .map_err(unavailable)?;
            let found = row.map(|r| decode(r, false)).transpose()?;
            tx.commit().await.map_err(problem)?;
            Ok(found)
        })
    }
}

/// Repair one page after an exclusive checkpoint. Use the fixed upper cmd_ ULID
/// as the dispatch key for every page of the scan. Retry the last committed page
/// after interruption. Concurrent completions are indexed by the live trigger.
pub struct BackfillReceiptLookup {
    /// Last scanned receipt. None starts before the first receipt.
    pub after: Option<PrefixedUlid>,
}

impl CommandBus<BackfillReceiptLookup> for PgStore {
    type Context = TenantScope;
    type Receipt = Option<PrefixedUlid>;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a TenantScope,
        through: &'a str,
        page: BackfillReceiptLookup,
    ) -> PortFuture<'a, Self::Receipt> {
        Box::pin(async move {
            PrefixedUlid::parse_with_prefix("cmd", through)
                .map_err(|_| ProblemCode::ValidationInvalid)?;
            if page
                .after
                .as_ref()
                .is_some_and(|id| id.prefix() != "cmd" || id.as_str() > through)
            {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let mut tx = self.begin_write(ctx).await.map_err(problem)?;
            sqlx::query("SET LOCAL lock_timeout = '2s'")
                .execute(tx.conn())
                .await
                .map_err(unavailable)?;
            sqlx::query("SET LOCAL statement_timeout = '30s'")
                .execute(tx.conn())
                .await
                .map_err(unavailable)?;
            let next: Option<String> = sqlx::query_scalar("WITH batch AS MATERIALIZED (
                    SELECT id FROM billium_idempotency_receipt WHERE id > $1 AND id <= $2 ORDER BY id LIMIT 1000
                ), indexed AS (
                    INSERT INTO billium_opaque_receipt_lookup SELECT s.* FROM batch
                    JOIN billium_opaque_receipt_source s ON s.receipt_id=batch.id ON CONFLICT (receipt_id) DO NOTHING
                ) SELECT CASE WHEN count(*) = 1000 AND max(id) < $2 THEN max(id) END FROM batch")
                .bind(page.after.as_ref().map_or("", PrefixedUlid::as_str)).bind(through)
                .fetch_one(tx.conn()).await.map_err(unavailable)?;
            let checkpoint = next
                .map(|id| PrefixedUlid::parse_with_prefix("cmd", &id))
                .transpose()
                .map_err(|_| ProblemCode::LookupUnavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(checkpoint)
        })
    }
}
