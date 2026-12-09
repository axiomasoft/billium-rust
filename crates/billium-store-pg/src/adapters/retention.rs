use billium_core::{ProblemCode, UtcTimestamp};
use billium_platform::{FeedPosition, valid_reference};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use sqlx::Row;

use super::{query::problem, receipt::unavailable};
use crate::{PgStore, TenantScope, TenantTx};

/// Read the retained floor and exclusive safe horizon for this seller.
pub struct ReadOutboxWatermark;

/// Pruned position and safe PostgreSQL transaction horizon in decimal text.
pub struct OutboxWatermark {
    /// Transaction ID of the last pruned event.
    pub pruned_transaction: String,
    /// Position of that event within the transaction.
    pub pruned_ordinal: String,
    /// Transactions below this exclusive bound can be consumed in order.
    pub safe_horizon: String,
}

/// Release at most 1000 delivered events from the safe prefix of this seller.
pub struct PruneEvents {
    /// Explicit retention cutoff. More recent events block pruning.
    pub before: UtcTimestamp,
    /// Maximum events to examine.
    pub limit: u16,
}

impl SemanticQuery<ReadOutboxWatermark> for PgStore {
    type Context = TenantScope;
    type Output = OutboxWatermark;

    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        _: ReadOutboxWatermark,
    ) -> PortFuture<'a, OutboxWatermark> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let row = sqlx::query(
                "SELECT coalesce(w.pruned_tx_id::text, '0') AS xid, coalesce(w.pruned_ordinal::text, '0') AS ordinal,
                    pg_snapshot_xmin(pg_current_snapshot())::text AS horizon
                 FROM (VALUES (1)) x LEFT JOIN billium_outbox_watermark w ON true",
            ).fetch_one(tx.conn()).await.map_err(unavailable)?;
            let result = OutboxWatermark {
                pruned_transaction: row.try_get("xid").map_err(unavailable)?,
                pruned_ordinal: row.try_get("ordinal").map_err(unavailable)?,
                safe_horizon: row.try_get("horizon").map_err(unavailable)?,
            };
            tx.commit().await.map_err(problem)?;
            Ok(result)
        })
    }
}

impl CommandBus<PruneEvents> for PgStore {
    type Context = TenantScope;
    type Receipt = i64;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a TenantScope,
        key: &'a str,
        command: PruneEvents,
    ) -> PortFuture<'a, i64> {
        Box::pin(async move {
            if !valid_reference(key) || !(1..=1000).contains(&command.limit) {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let mut tx = self.begin_write(ctx).await.map_err(problem)?;
            lock_outbox_floor(&mut tx).await?;
            sqlx::query("SELECT set_config('billium.outbox_prune', 'on', true)")
                .execute(tx.conn())
                .await
                .map_err(unavailable)?;
            let count = sqlx::query_scalar(
                "WITH candidates AS (
                    SELECT e.id, e.tx_id, e.ordinal, e.occurred_at < least($1::text::timestamptz, statement_timestamp())
                       AND e.tx_id < pg_snapshot_xmin(pg_current_snapshot())
                       AND NOT EXISTS (SELECT FROM billium_outbox_delivery d
                                       WHERE d.event_id = e.id AND d.status <> 'delivered')
                       AND NOT EXISTS (SELECT FROM billium_feed_bootstrap_lease b
                                       WHERE b.acknowledged_at IS NULL AND b.expires_at > statement_timestamp()
                                       AND (b.base_tx_id, b.base_ordinal) < (e.tx_id, e.ordinal)) AS eligible
                    FROM billium_outbox_event e ORDER BY tx_id, ordinal LIMIT $2
                 ), prefix AS (
                    SELECT id, bool_and(eligible) OVER (ORDER BY tx_id, ordinal) AS safe FROM candidates
                 ), removed AS (
                    DELETE FROM billium_outbox_event e USING prefix p WHERE p.id = e.id AND p.safe
                    RETURNING e.tx_id, e.ordinal
                 ), floor AS (
                    SELECT tx_id, ordinal FROM removed ORDER BY tx_id DESC, ordinal DESC LIMIT 1
                 ), advanced AS (
                    UPDATE billium_outbox_watermark w SET pruned_tx_id = f.tx_id, pruned_ordinal = f.ordinal
                    FROM floor f WHERE (w.pruned_tx_id, w.pruned_ordinal) < (f.tx_id, f.ordinal)
                 )
                 SELECT count(*) FROM removed",
            ).bind(command.before.to_string()).bind(i64::from(command.limit))
                .fetch_one(tx.conn()).await.map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(count)
        })
    }
}

pub(super) fn position((xid, ordinal): (String, i64)) -> Result<FeedPosition, ProblemCode> {
    Ok(FeedPosition {
        tx_id: xid.parse().map_err(|_| ProblemCode::LookupUnavailable)?,
        ordinal,
    })
}

pub(super) async fn lock_outbox_floor(tx: &mut TenantTx) -> Result<FeedPosition, ProblemCode> {
    sqlx::query("INSERT INTO billium_outbox_watermark DEFAULT VALUES ON CONFLICT DO NOTHING")
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
    // Serialize pruning and bootstrap. In REPEATABLE READ, a floor advanced since
    // the snapshot causes a serialization failure instead of leaving an unpinned gap.
    position(
        sqlx::query_as(
            "SELECT pruned_tx_id::text, pruned_ordinal FROM billium_outbox_watermark FOR UPDATE",
        )
        .fetch_one(tx.conn())
        .await
        .map_err(unavailable)?,
    )
}

pub(super) async fn outbox_floor(tx: &mut TenantTx) -> Result<FeedPosition, ProblemCode> {
    sqlx::query_as("SELECT pruned_tx_id::text, pruned_ordinal FROM billium_outbox_watermark")
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .map(position)
        .transpose()
        .map(Option::unwrap_or_default)
}
