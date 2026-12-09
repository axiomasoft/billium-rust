use billium_core::ProblemCode;
use billium_ledger::{
    AllocationByOperation, PaymentStatus, ReadPaymentStatus, ReadRefundAuthorization,
    RefundAuthorization,
};
use billium_platform::{JsonObject, ReceiptResult, valid_reference};
use billium_ports::{PortFuture, SemanticQuery};
use sqlx::Row;

use super::{invoice::money, unavailable};
use crate::{PgStore, TenantScope, TenantTx, adapters::query::problem};

async fn status(
    tx: &mut TenantTx,
    query: &ReadPaymentStatus,
) -> Result<(String, PaymentStatus), ProblemCode> {
    if !valid_reference(&query.source_authority) || !valid_reference(&query.operation_ref) {
        return Err(ProblemCode::ValidationInvalid);
    }
    let r=sqlx::query("SELECT p.id,p.currency,p.allocated_minor,p.applied_revision IS NOT NULL AS applied,
        p.held OR EXISTS(SELECT FROM billium_observed_payment d WHERE d.parent_id=p.id AND d.held) AS held,
        coalesce(r.captured_minor,0) AS captured,coalesce(r.refunded_minor,0) AS refunded,
        greatest(latest.captured_minor-latest.authorized_minor,0) AS over_captured,
        greatest(latest.refunded_minor-latest.captured_minor,0) AS over_refunded,
        (SELECT h.hold_reason FROM billium_payment_revision h JOIN billium_observed_payment d ON d.id=h.payment_id
            WHERE (d.id=p.id OR d.parent_id=p.id) AND d.held AND h.hold_reason IS NOT NULL
            ORDER BY h.received_at DESC,h.receipt_id DESC LIMIT 1) AS reason,
        EXISTS(SELECT FROM billium_refund_comparison c WHERE c.payment_id=p.id AND c.mismatch AND c.resolved_by IS NULL) AS refund_mismatch,
        EXISTS(SELECT FROM billium_pending_payment_observation q WHERE q.source_authority=p.source_authority AND q.operation_ref=p.operation_ref) AS pending
        FROM billium_observed_payment p LEFT JOIN billium_payment_revision r ON r.payment_id=p.id AND r.revision=p.applied_revision
        JOIN LATERAL(SELECT * FROM billium_payment_revision v WHERE v.payment_id=p.id ORDER BY v.revision DESC LIMIT 1) latest ON true
        WHERE p.source_authority=$1 AND p.operation_ref=$2 AND p.parent_id IS NULL")
        .bind(&query.source_authority).bind(&query.operation_ref).fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
    let currency: &str = r.try_get("currency").map_err(unavailable)?;
    let funds = |name| money(r.try_get(name).map_err(unavailable)?, currency);
    Ok((
        r.try_get("id").map_err(unavailable)?,
        PaymentStatus {
            captured: funds("captured")?,
            refunded: funds("refunded")?,
            allocated: funds("allocated_minor")?,
            applied: r.try_get("applied").map_err(unavailable)?,
            held: r.try_get("held").map_err(unavailable)?,
            pending: r.try_get("pending").map_err(unavailable)?,
            refund_mismatch: r.try_get("refund_mismatch").map_err(unavailable)?,
            discrepancy: r.try_get("reason").map_err(unavailable)?,
            over_captured: funds("over_captured")?,
            over_refunded: funds("over_refunded")?,
        },
    ))
}

impl SemanticQuery<ReadPaymentStatus> for PgStore {
    type Context = TenantScope;
    type Output = PaymentStatus;
    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        query: ReadPaymentStatus,
    ) -> PortFuture<'a, PaymentStatus> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let (_, status) = status(&mut tx, &query).await?;
            tx.commit().await.map_err(problem)?;
            Ok(status)
        })
    }
}

impl SemanticQuery<ReadRefundAuthorization> for PgStore {
    type Context = TenantScope;
    type Output = RefundAuthorization;
    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        query: ReadRefundAuthorization,
    ) -> PortFuture<'a, RefundAuthorization> {
        Box::pin(async move {
            Ok(self
                .execute(ctx, query.payment)
                .await?
                .refund_authorization(query.requested)?)
        })
    }
}

impl SemanticQuery<AllocationByOperation> for PgStore {
    type Context = TenantScope;
    type Output = Vec<JsonObject>;
    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        query: AllocationByOperation,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let (id, _) = status(&mut tx, &query.0).await?;
            let results: Vec<String> = sqlx::query_scalar(
                "SELECT r.result FROM billium_idempotency_receipt r
                WHERE r.id IN (SELECT receipt_id FROM billium_allocation WHERE payment_id=$1
                    UNION SELECT receipt_id FROM billium_payment_revision WHERE payment_id=$1)
                ORDER BY r.id COLLATE \"C\"",
            )
            .bind(id)
            .fetch_all(tx.conn())
            .await
            .map_err(unavailable)?;
            let receipts = results
                .iter()
                .map(|s| match ReceiptResult::from_stored(s.as_bytes())? {
                    ReceiptResult::Accepted { body, .. } => Ok(body),
                    _ => Err(ProblemCode::LookupUnavailable),
                })
                .collect::<Result<_, _>>()?;
            tx.commit().await.map_err(problem)?;
            Ok(receipts)
        })
    }
}
