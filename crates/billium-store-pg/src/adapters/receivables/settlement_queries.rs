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

impl SemanticQuery<crate::ReadLedgerPayment> for PgStore {
    type Context = crate::ObservationContext;
    type Output = JsonObject;

    fn execute<'a>(
        &'a self,
        ctx: &'a Self::Context,
        query: crate::ReadLedgerPayment,
    ) -> PortFuture<'a, JsonObject> {
        use billium_core::{Money, MoneyWire};
        use serde_json::{Value, json};
        Box::pin(async move {
            let mut tx = self
                .begin_observation(&ctx.financial.scope, &ctx.grant.key()?, false)
                .await
                .map_err(problem)?;
            let payment = ReadPaymentStatus {
                source_authority: ctx.grant.source.clone(),
                operation_ref: query.0,
            };
            let (id, status) = status(&mut tx, &payment).await?;
            let row = sqlx::query("SELECT p.provider_account_ref, i.billing_account_ref, r.revision,r.state,r.requested_minor,r.authorized_minor
                FROM billium_observed_payment p LEFT JOIN billium_settlement_intent i ON i.business_intent_ref=p.business_intent_ref
                LEFT JOIN billium_payment_revision r ON r.payment_id=p.id AND r.revision=p.applied_revision WHERE p.id=$1")
                .bind(&id).fetch_one(tx.conn()).await.map_err(unavailable)?;
            // Match the newest ledger revision to custody under this principal's RLS grant.
            // The inbox id is derived inside the subquery/CTE so the join compares two plain
            // columns: under FORCE RLS a qual containing non-leakproof functions (|| and substr)
            // cannot be an index condition, which turned this lookup into a full inbox scan.
            let payload: String = sqlx::query_scalar(
                "SELECT m.payload FROM (SELECT 'ibx_' || substr(receipt_id,5) AS inbox_id FROM billium_payment_revision
                 WHERE payment_id=$1 ORDER BY revision DESC LIMIT 1) r JOIN billium_inbox_message m
                 ON m.id=r.inbox_id",
            )
            .bind(&id)
            .fetch_optional(tx.conn())
            .await
            .map_err(unavailable)?
            .ok_or(ProblemCode::AuthDenied)?;
            let evidence: Vec<String> = sqlx::query_scalar(
                "WITH r AS MATERIALIZED (SELECT 'ibx_' || substr(receipt_id,5) AS inbox_id, revision
                    FROM billium_payment_revision WHERE payment_id=$1)
                 SELECT m.payload::jsonb->>'evidenceRef' FROM r JOIN billium_inbox_message m
                 ON m.id=r.inbox_id GROUP BY 1 ORDER BY min(r.revision)")
                .bind(id).fetch_all(tx.conn()).await.map_err(unavailable)?;
            let v: Value =
                serde_json::from_str(&payload).map_err(|_| ProblemCode::LookupUnavailable)?;
            let currency = status.captured.currency;
            let wire = |n| MoneyWire(Money::new(n, currency));
            let account: Option<String> =
                row.try_get("billing_account_ref").map_err(unavailable)?;
            let pending = status.pending || account.is_none();
            let mut result = json!({"paymentRef":payment.operation_ref,"sourceAuthority":payment.source_authority,
                "providerAccountRef":row.try_get::<String,_>("provider_account_ref").map_err(unavailable)?,
                "observed":{"revision":v["operationRevision"],"authorizedTotal":v["authorizedTotal"],"capturedTotal":v["capturedTotal"],
                "refundedTotal":v["refundedTotal"],"voidedTotal":wire(0),"evidenceRefs":evidence,"observedAt":v["observedAt"]},
                "financialHold":{"active":status.held,"reasonCodes":status.discrepancy.iter().collect::<Vec<_>>(),
                "discrepancyRefs":v["discrepancy"]["discrepancyRef"].as_str().into_iter().collect::<Vec<_>>()},
                "exposure":{"currency":currency,"overCaptured":MoneyWire(status.over_captured),"overRefunded":MoneyWire(status.over_refunded)},
                "spendable":if pending {wire(0)} else {MoneyWire(status.spendable()?)},
                "projectionStatus":if status.held {"held_discrepancy"} else if pending {"allocation_pending"} else {"current"},
                "bootstrap":{"status":"not_started"},"reconciliation":{"status":if status.refund_mismatch {"discrepancy"} else if status.refunded.minor>0 {"pending"} else {"not_started"}}});
            if pending {
                result["pendingAllocationReason"] = json!(if status.pending {
                    "parked_observation"
                } else {
                    "unapplied_observation"
                });
            }
            if let Some(account) = account {
                result["billingAccountRef"] = json!(account);
            }
            if status.applied {
                result["applied"] = json!({"revision":row.try_get::<i64,_>("revision").map_err(unavailable)?,
                    "state":row.try_get::<String,_>("state").map_err(unavailable)?,
                    "requested":wire(row.try_get("requested_minor").map_err(unavailable)?),
                    "authorizedTotal":wire(row.try_get("authorized_minor").map_err(unavailable)?),
                    "capturedTotal":MoneyWire(status.captured),"refundedTotal":MoneyWire(status.refunded),"allocated":MoneyWire(status.allocated),
                    "unallocated":wire((status.normal_capacity()?.minor-status.allocated.minor).max(0))});
            }
            tx.commit().await.map_err(problem)?;
            Ok(JsonObject::encode(&result)?)
        })
    }
}
