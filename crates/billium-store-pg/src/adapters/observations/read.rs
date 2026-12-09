use billium_core::{CurrencyCode, Money, ProblemCode};
use billium_ledger::{AppliedPayment, ReadAppliedPayment};
use billium_platform::valid_reference;
use billium_ports::{PortFuture, SemanticQuery};
use sqlx::Row;

use crate::{
    PgStore, TenantScope,
    adapters::{query::problem, receipt::unavailable},
};

impl SemanticQuery<ReadAppliedPayment> for PgStore {
    type Context = TenantScope;
    type Output = Option<AppliedPayment>;

    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        query: ReadAppliedPayment,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            if !valid_reference(&query.source_authority) || !valid_reference(&query.operation_ref) {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let row = sqlx::query("SELECT p.currency,p.held,r.revision,r.state,r.requested_minor,r.authorized_minor,r.captured_minor,r.refunded_minor
                FROM billium_observed_payment p JOIN billium_payment_revision r ON r.payment_id=p.id AND r.revision=p.applied_revision
                WHERE p.source_authority=$1 AND p.operation_ref=$2 AND p.parent_id IS NULL")
                .bind(query.source_authority).bind(query.operation_ref).fetch_optional(tx.conn()).await.map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            let Some(row) = row else {
                return Ok(None);
            };
            let currency = CurrencyCode::parse(row.try_get("currency").map_err(unavailable)?)
                .map_err(|_| ProblemCode::LookupUnavailable)?;
            let money = |column| {
                row.try_get(column)
                    .map(|minor| Money::new(minor, currency))
                    .map_err(unavailable)
            };
            Ok(Some(AppliedPayment {
                revision: row.try_get("revision").map_err(unavailable)?,
                state: row.try_get("state").map_err(unavailable)?,
                requested: money("requested_minor")?,
                authorized: money("authorized_minor")?,
                captured: money("captured_minor")?,
                refunded: money("refunded_minor")?,
                held: row.try_get("held").map_err(unavailable)?,
            }))
        })
    }
}
