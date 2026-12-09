use super::reconciliation::{MODULES, lock_due};
use super::{ExecutionContext, PgExecution, applied, prepare, unavailable, with_prefix};
use crate::{PgFinancialRunner, TenantTx};
use billium_core::{ProblemCode, UtcTimestamp};
use billium_execution::{
    ExecutionCommand, PaymentAction, ReadReconciliation, ReconciliationState, ReplayAuthorization,
    ReplayOriginal, WriterLease, verify_lease,
};
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
    JsonObject, OperationClass, ReceiptResult, valid_reference,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};

struct Authorize<'a> {
    ctx: &'a ExecutionContext,
    original: ReconciliationState,
    permission: Result<(WriterLease, ReplayAuthorization), ProblemCode>,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for Authorize<'_> {
    const KIND: &'static str = "execution.original_replay.v1";
    const MODULES: &'static [&'static str] = MODULES;
    const CLASS: OperationClass = OperationClass::UnknownResolution;
    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let request: ReplayOriginal = cmd.input().decode()?;
        let original = &self.original;
        let now = lock_due(tx, &self.ctx.namespace, original).await?;
        if original.window.is_none()
            || !original
                .review
                .as_ref()
                .is_some_and(|r| r.replay_eligible && r.review_ref == request.review_ref)
        {
            return Err(ProblemCode::RecoveryRequired.into());
        }
        let (writer, grant) = self.permission.as_ref().map_err(|p| *p)?;
        let session = self
            .ctx
            .financial
            .session
            .as_ref()
            .ok_or(ProblemCode::RecoveryRequired)?;
        let root = &original.attempt.reservation;
        verify_lease(
            writer,
            &root.admission.merchant,
            &root.intent,
            &session.owner_session_ref,
            session.authority_epoch,
            now,
        )?;
        if grant.approval_ref != request.approval_ref
            || grant.attempt_ref != request.attempt_ref
            || grant.writer_lease_ref != writer.lease_ref
            || grant.expires_at.inner() > writer.expires_at.inner()
            || grant.expires_at.inner() <= now.inner()
            || original
                .latest_replay
                .as_ref()
                .is_some_and(|prior| prior.request_digest != grant.request_digest)
            || !billium_ledger::valid_digest(&grant.request_digest)
        {
            return Err(ProblemCode::RecoveryRequired.into());
        }
        let class = match original.attempt.operation.action {
            PaymentAction::Execute | PaymentAction::Authorize => OperationClass::NewIntent,
            PaymentAction::Refund => OperationClass::OriginalOwnerRefund,
            _ => OperationClass::FrozenIntentCompletion,
        };
        crate::adapters::financial_runner::admit_modules(tx, MODULES, class).await?;
        let body = JsonObject::encode(grant)?;
        let id = with_prefix(cmd.id(), "rpl")?;
        let changed = sqlx::query(
            "INSERT INTO billium_execution_original_replay
            (id,namespace,attempt_ref,review_ref,approval_ref,grant_body) VALUES ($1,$2,$3,$4,$5,$6)
            ON CONFLICT DO NOTHING",
        )
        .bind(id.as_str())
        .bind(&self.ctx.namespace)
        .bind(request.attempt_ref.as_str())
        .bind(request.review_ref.as_str())
        .bind(&request.approval_ref)
        .bind(body.canonical()?)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?
        .rows_affected();
        if changed != 1 {
            return Err(ProblemCode::RecoveryRequired.into());
        }
        sqlx::query("UPDATE billium_execution_attempt SET last_replay_ref=$1,
            replay_deadline=greatest(replay_deadline,$2::text::timestamptz),retry_at=$2::text::timestamptz WHERE id=$3")
            .bind(id.as_str()).bind(grant.expires_at.to_string()).bind(request.attempt_ref.as_str()).execute(tx.conn()).await.map_err(unavailable)?;
        Ok(applied(
            cmd,
            "execution.original_replay.authorized.v1",
            body,
            self.at,
            true,
        )?)
    }
    async fn project(
        &self,
        _: &mut TenantTx,
        _: &FinancialCommand,
        _: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        Ok(())
    }
}

impl CommandBus<ExecutionCommand<ReplayOriginal>> for PgExecution {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;
    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        request: ExecutionCommand<ReplayOriginal>,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            if !ctx.replay_original {
                return Err(ProblemCode::AuthDenied.into());
            }
            if !valid_reference(&request.input.approval_ref) {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let (cmd, key) = prepare(
                request.id,
                &[&ctx.financial.scope.installation, &ctx.namespace],
                key,
                &request.input,
            )?;
            let original = self
                .execute(ctx, ReadReconciliation(request.input.attempt_ref))
                .await?;
            let permission = async {
                if !original.retry_due
                    || original.outcome.is_some()
                    || !original.review.as_ref().is_some_and(|r| {
                        r.replay_eligible && r.review_ref == request.input.review_ref
                    })
                {
                    return Err(ProblemCode::RecoveryRequired);
                }
                let writer = self
                    .writer
                    .as_ref()
                    .ok_or(ProblemCode::RecoveryRequired)?
                    .verify(
                        &ctx.financial,
                        &ctx.namespace,
                        &original.attempt.reservation.intent,
                    )
                    .await
                    .map_err(|p| p.code())?;
                let grant = self
                    .replay
                    .as_ref()
                    .ok_or(ProblemCode::RecoveryRequired)?
                    .authorize(
                        &ctx.financial,
                        &ctx.namespace,
                        &original,
                        &request.input.approval_ref,
                        &writer,
                    )
                    .await
                    .map_err(|p| p.code())?;
                Ok((writer, grant))
            }
            .await;
            let receipt = PgFinancialRunner::new(
                self.store.clone(),
                Authorize {
                    ctx,
                    original,
                    permission,
                    at: request.at,
                },
            )
            .dispatch(&ctx.financial, &key, cmd)
            .await?;
            if !receipt.replayed
                && let ReceiptResult::Accepted { body, .. } = &receipt.result
            {
                let grant = body.decode()?;
                self.replay
                    .as_ref()
                    .ok_or(ProblemCode::RecoveryRequired)?
                    .invoke(&ctx.financial, &ctx.namespace, &grant)
                    .await?;
            }
            Ok(receipt)
        })
    }
}
