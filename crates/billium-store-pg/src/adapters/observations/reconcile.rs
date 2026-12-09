use billium_core::{ProblemCode, UtcTimestamp, scan_json_strict};
use billium_ledger::ReconcileRefunds;
use billium_platform::{
    AppliedCommand, BusinessRefusal, FinancialCommand, FinancialOperation, JsonObject,
    OperationClass, OutboxEvent, valid_reference,
};
use serde_json::json;

use crate::{
    TenantTx,
    adapters::{control_receipt::with_prefix, receipt::unavailable},
};

/// Install on PgFinancialRunner for a seller-authorized reconciliation job.
pub struct RefundReconciler {
    at: UtcTimestamp,
}

impl RefundReconciler {
    /// Inject the reconciliation job's clock.
    pub fn new(at: UtcTimestamp) -> Self {
        Self { at }
    }
}

impl FinancialOperation<TenantTx> for RefundReconciler {
    const KIND: &'static str = "ledger.refund_reconcile";
    const MODULES: &'static [&'static str] = &["ledger", "platform"];
    const CLASS: OperationClass = OperationClass::ObservedFactRecording;

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let q: ReconcileRefunds = cmd.input().decode()?;
        if !valid_reference(&q.payment_ref)
            || !valid_reference(&q.source_authority)
            || q.received_through.inner() > self.at.inner()
        {
            return Err(ProblemCode::ValidationInvalid.into());
        }
        let (pay,revision,expected,currency): (String,i64,i64,String) = sqlx::query_as(
            "SELECT p.id,r.revision,r.refunded_minor,p.currency FROM billium_observed_payment p JOIN billium_payment_revision r
             ON r.payment_id=p.id AND r.revision=p.applied_revision WHERE p.source_authority=$1 AND p.operation_ref=$2
             AND p.parent_id IS NULL FOR UPDATE OF p")
            .bind(&q.source_authority).bind(&q.payment_ref).fetch_optional(tx.conn()).await.map_err(unavailable)?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        let waiting: bool = sqlx::query_scalar("SELECT EXISTS (SELECT FROM billium_payment_revision r
            JOIN billium_observed_payment p ON p.id=r.payment_id WHERE (p.id=$1 OR p.parent_id=$1) AND r.received_at>$2::text::timestamptz)")
            .bind(&pay).bind(q.received_through.to_string()).fetch_one(tx.conn()).await.map_err(unavailable)?;
        if waiting {
            return Ok(AppliedCommand {
                class: Self::KIND.into(),
                body: JsonObject::encode(&json!({"status":"waiting"}))?,
                events: vec![],
            });
        }
        let rows: Vec<(String,i64,i64)> = sqlx::query_as("SELECT p.operation_ref,r.revision,r.captured_minor
            FROM billium_observed_payment p JOIN billium_payment_revision r ON p.id=r.payment_id AND p.applied_revision=r.revision
            WHERE p.parent_id=$1 AND r.mode='refund_detail' AND r.state='succeeded' ORDER BY p.operation_ref COLLATE \"C\"")
            .bind(&pay).fetch_all(tx.conn()).await.map_err(unavailable)?;
        let mut total = 0_i128;
        let mut refunds = Vec::with_capacity(rows.len());
        for (reference, rev, captured) in rows {
            total += i128::from(captured);
            refunds.push(
                json!({"operationRef":reference,"revision":rev,"captured":captured.to_string()}),
            );
        }
        let basis = json!({"normalization":"refund-basis/1","paymentRef":q.payment_ref,
            "chargeRevision":revision,"chargeRefunded":expected.to_string(),"refunds":refunds});
        let digest = scan_json_strict(basis.to_string().as_bytes())
            .and_then(|v| v.envelope_digest("basisDigest"))
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        let mismatch = total != i128::from(expected);
        let inserted = sqlx::query(
            "INSERT INTO billium_refund_comparison (receipt_id,payment_id,basis_digest,mismatch)
            VALUES ($1,$2,$3,$4) ON CONFLICT (payment_id,basis_digest) DO NOTHING",
        )
        .bind(cmd.id().as_str())
        .bind(&pay)
        .bind(&digest)
        .bind(mismatch)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?
        .rows_affected();
        let resolved = if inserted == 1 && !mismatch {
            sqlx::query("UPDATE billium_refund_comparison SET resolved_by=$1 WHERE payment_id=$2 AND mismatch AND resolved_by IS NULL")
                .bind(cmd.id().as_str()).bind(&pay).execute(tx.conn()).await.map_err(unavailable)?.rows_affected()
        } else {
            0
        };
        let recorded = mismatch && inserted == 1;
        let body = JsonObject::encode(
            &json!({"payment_ref":q.payment_ref,"charge_revision":revision,"currency":currency,
            "expected_minor":expected.to_string(),"actual_minor":total.to_string(),"comparison_basis_digest":digest,
            "recorded":recorded,"resolved":resolved,"financial_hold":false}),
        )?;
        let mut events = vec![];
        if recorded {
            events.push(OutboxEvent {
                id: with_prefix(cmd.id(), "evt")?,
                topic: "discrepancy.recorded.v1".into(),
                occurred_at: self.at,
                payload: body.clone(),
            });
        }
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body,
            events,
        })
    }

    async fn project(
        &self,
        _: &mut TenantTx,
        _: &FinancialCommand,
        _: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        // The comparison itself is the durable source record. This job never moves funds.
        Ok(())
    }
}
