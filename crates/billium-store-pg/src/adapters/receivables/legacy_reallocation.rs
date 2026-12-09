use billium_core::{ProblemCode, UtcTimestamp};
use billium_ledger::{ReallocatePayment, ReallocationMode};
use billium_platform::{
    AppliedCommand, BusinessRefusal, FinancialCommand, FinancialOperation, ReceiptResult,
    valid_reference,
};
use billium_ports::{PortFuture, SemanticQuery};
use serde::Deserialize;

use super::{project_invoice_issue, unavailable, write_linked_ledger};
use crate::{ObservationContext, PgStore, TenantTx, adapters::query::problem};

/// Resolves the refund basis from the current seller ledger for legacy clients
/// whose command only identifies the original payment and release policy.
pub struct LegacyReallocation {
    source: String,
    at: UtcTimestamp,
}

impl LegacyReallocation {
    /// Bind the executor from a trusted host grant, independent of the wire body.
    pub fn new(source: String, at: UtcTimestamp) -> Self {
        Self { source, at }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    payment_ref: String,
    policy_version: String,
    mode: ReallocationMode,
}

impl FinancialOperation<TenantTx> for LegacyReallocation {
    const KIND: &'static str = "allocation.reallocate.v1";
    const MODULES: &'static [&'static str] = &["platform", "ledger"];

    async fn apply(
        &self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let input: Input = command.input().decode()?;
        if !valid_reference(&input.payment_ref) {
            return Err(ProblemCode::ValidationInvalid.into());
        }
        let refunded_minor = sqlx::query_scalar(
            "SELECT r.refunded_minor FROM billium_observed_payment p
             JOIN billium_payment_revision r ON r.payment_id=p.id AND r.revision=p.applied_revision
             WHERE p.source_authority=$1 AND p.operation_ref=$2 AND p.parent_id IS NULL",
        )
        .bind(&self.source)
        .bind(&input.payment_ref)
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .ok_or(ProblemCode::ReferenceUnknown)?;
        // The reused ledger mutation locks the payment and checks the exact pinned basis.
        Ok(write_linked_ledger(
            tx,
            command,
            &ReallocatePayment {
                source_authority: self.source.clone(),
                payment_ref: input.payment_ref,
                refunded_minor,
                policy_version: input.policy_version,
                mode: input.mode,
            },
            self.at,
        )
        .await?)
    }
    async fn project(
        &self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        applied: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        project_invoice_issue(tx, command, &applied.events).await
    }
}

/// Find an immutable reallocation receipt under its original executor and seller.
pub struct ReadReallocationReceipt(pub String);

impl SemanticQuery<ReadReallocationReceipt> for PgStore {
    type Context = ObservationContext;
    type Output = Option<ReceiptResult>;

    fn execute<'a>(
        &'a self,
        ctx: &'a Self::Context,
        query: ReadReallocationReceipt,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            if !valid_reference(&query.0) {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let mut tx = self
                .begin_read(&ctx.financial.scope)
                .await
                .map_err(problem)?;
            let raw: Option<String> = sqlx::query_scalar(
                "SELECT r.result FROM billium_ledger_origin o
                 JOIN billium_idempotency_receipt r ON r.id=o.id
                 WHERE o.receipt_ref=$1 AND r.outcome='accepted'
                   AND r.result::jsonb->>'class'='ledger.reallocation'
                   AND r.result::jsonb#>>'{body,source_authority}'=$2",
            )
            .bind(query.0)
            .bind(&ctx.grant.source)
            .fetch_optional(tx.conn())
            .await
            .map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(raw
                .map(|raw| ReceiptResult::from_stored(raw.as_bytes()))
                .transpose()?)
        })
    }
}
