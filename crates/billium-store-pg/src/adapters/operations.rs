use billium_core::ProblemCode;
use billium_platform::OperationClass;
use billium_ports::{PortFuture, SemanticQuery};

use super::{
    ObservationContext, PgStore, financial_runner::admit, query::problem, receipt::unavailable,
};
use crate::FinancialContext;

/// Check a writable runtime connection and the selected module and session barriers.
pub struct CheckServerAdmission(pub Vec<&'static str>);

impl SemanticQuery<CheckServerAdmission> for PgStore {
    type Context = FinancialContext;
    type Output = ();

    fn execute<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        query: CheckServerAdmission,
    ) -> PortFuture<'a, ()> {
        Box::pin(async move {
            let mut tx = self.begin_write(&ctx.scope).await.map_err(problem)?;
            let writable: bool = sqlx::query_scalar(
                "SELECT NOT pg_is_in_recovery() AND current_setting('transaction_read_only') = 'off'
                 AND NOT EXISTS (SELECT FROM pg_roles WHERE pg_has_role(current_user, oid, 'MEMBER')
                    AND (rolsuper OR rolcreatedb OR rolcreaterole OR rolreplication OR rolbypassrls
                         OR rolname IN ('pg_read_all_data', 'pg_write_all_data')))
                 AND NOT EXISTS (SELECT FROM pg_database WHERE datname = current_database()
                    AND pg_has_role(current_user, datdba, 'MEMBER'))
                 AND NOT EXISTS (SELECT FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
                    WHERE n.nspname::text = $1 AND left(c.relname, 8) = 'billium_'
                    AND pg_has_role(current_user, c.relowner, 'MEMBER'))",
            )
            .bind(&self.schema.0)
            .fetch_one(tx.conn())
            .await
            .map_err(unavailable)?;
            if !writable {
                return Err(ProblemCode::AuthDenied.into());
            }
            admit(&mut tx, ctx, &query.0, OperationClass::NewIntent).await?;
            tx.commit().await.map_err(problem)
        })
    }
}

/// Read operational gauges at one scoped snapshot. Optional tables are read only
/// when their corresponding projection is configured.
pub struct ReadOperationalMetrics {
    /// Include unresolved attempts and their expired writer windows.
    pub execution: bool,
    /// Compare persisted balance checkpoints with their journal deltas by currency.
    pub accounting: bool,
}

/// Signed difference in minor units between the latest checkpoint and the sum of its deltas.
pub struct BalanceDelta {
    /// ISO currency code.
    pub currency: String,
    /// Open receivables.
    pub receivables: i64,
    /// Unapplied cash.
    pub cash: i64,
    /// Open exposure.
    pub exposure: i64,
}

/// Operational gauges from the seller and observation grant's RLS scope.
pub struct OperationalMetrics {
    /// Age of the oldest undelivered outbox message in whole seconds.
    pub lag_seconds: i64,
    /// Parked outbox deliveries and inbox custody messages.
    pub parked: i64,
    /// Expired outbox claims.
    pub expired_claims: i64,
    /// Attempts without outcome after their request deadline (including legacy attempts).
    pub unknown: Option<i64>,
    /// Unresolved attempts with an expired request deadline.
    pub expired_attempts: Option<i64>,
    /// Internal reconciliation by currency.
    pub balances: Vec<BalanceDelta>,
}

impl SemanticQuery<ReadOperationalMetrics> for PgStore {
    type Context = ObservationContext;
    type Output = OperationalMetrics;

    fn execute<'a>(
        &'a self,
        ctx: &'a ObservationContext,
        query: ReadOperationalMetrics,
    ) -> PortFuture<'a, OperationalMetrics> {
        Box::pin(async move {
            let scope = ctx.grant.key()?;
            let mut tx = self
                .begin_observation(&ctx.financial.scope, &scope, false)
                .await
                .map_err(problem)?;
            let (lag_seconds, parked, expired_claims) = sqlx::query_as(
                "SELECT coalesce(greatest(0, floor(extract(epoch FROM
                    transaction_timestamp() - min(coalesce(e.occurred_at, d.available_at))))), 0)::bigint,
                 count(*) FILTER (WHERE d.status = 'parked') +
                    (SELECT count(*) FROM billium_inbox_message
                        WHERE status IN ('parked_gap', 'parked_dependency')),
                 count(*) FILTER (WHERE d.status = 'in_flight' AND d.claim_until <= transaction_timestamp())
                 FROM billium_outbox_delivery d
                 LEFT JOIN billium_outbox_event e ON e.id = d.event_id
                 WHERE d.status <> 'delivered'",
            )
            .fetch_one(tx.conn())
            .await
            .map_err(unavailable)?;
            let (unknown, expired_attempts) = if query.execution {
                let (unknown, expired): (i64, i64) = sqlx::query_as(
                    "SELECT count(*) FILTER (WHERE request_deadline IS NULL OR request_deadline <= transaction_timestamp()),
                            count(*) FILTER (WHERE request_deadline <= transaction_timestamp())
                     FROM billium_execution_attempt WHERE outcome IS NULL",
                )
                .fetch_one(tx.conn())
                .await
                .map_err(unavailable)?;
                (Some(unknown), Some(expired))
            } else {
                (None, None)
            };
            let balances = if query.accounting {
                sqlx::query_as::<_, (String, i64, i64, i64)>(
                    "WITH totals AS (
                        SELECT currency, sum(ar_delta) AS ar, sum(cash_delta) AS cash,
                               sum(exposure_delta) AS exposure, max(cursor_seq) AS head
                          FROM billium_balance_checkpoint GROUP BY currency
                     )
                     SELECT c.currency, (c.open_ar-t.ar)::bigint AS receivables,
                            (c.unapplied_cash-t.cash)::bigint AS cash,
                            (c.open_exposure-t.exposure)::bigint AS exposure
                       FROM totals t JOIN billium_balance_checkpoint c ON c.cursor_seq = t.head
                       ORDER BY c.currency",
                )
                .fetch_all(tx.conn())
                .await
                .map_err(unavailable)?
                .into_iter()
                .map(|(currency, receivables, cash, exposure)| BalanceDelta {
                    currency,
                    receivables,
                    cash,
                    exposure,
                })
                .collect()
            } else {
                Vec::new()
            };
            tx.commit().await.map_err(problem)?;
            Ok(OperationalMetrics {
                lag_seconds,
                parked,
                expired_claims,
                unknown,
                expired_attempts,
                balances,
            })
        })
    }
}
