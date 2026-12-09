use super::{ExecutionContext, PgExecution, applied, prepare, problem, unavailable, with_prefix};
use crate::{
    PgFinancialRunner, TenantTx,
    adapters::collection::{self, egress},
};
use billium_collection::SOURCE_CONTEXT;
use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_execution::{
    DispatchPayment, PaymentAction, PaymentAttempt, ProviderCapacity, ProviderOperation,
    ProviderOutcome, Reservation, WriterLease, verify_lease,
};
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
    JsonObject, OperationClass, ReceiptResult,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};

const MODULES: &[&str] = &["platform", "ledger", "execution"];

/// Read the frozen root by its scoped reservation identity.
async fn root(
    tx: &mut TenantTx,
    namespace: &str,
    id: &PrefixedUlid,
) -> Result<Reservation, ProblemCode> {
    let row: String = sqlx::query_scalar(
        "SELECT body FROM billium_execution_reservation WHERE namespace=$1 AND id=$2",
    )
    .bind(namespace)
    .bind(id.as_str())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::ReferenceUnknown)?;
    JsonObject::parse(row.as_bytes())?.decode()
}

impl SemanticQuery<PrefixedUlid> for PgExecution {
    type Context = ExecutionContext;
    type Output = Reservation;
    fn execute<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        id: PrefixedUlid,
    ) -> PortFuture<'a, Reservation> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_read(&ctx.financial.scope)
                .await
                .map_err(problem)?;
            let reservation = root(&mut tx, &ctx.namespace, &id).await?;
            tx.commit().await.map_err(problem)?;
            Ok(reservation)
        })
    }
}

struct Start<'a> {
    ctx: &'a ExecutionContext,
    reservation: Result<Reservation, ProblemCode>,
    lease: Result<WriterLease, ProblemCode>,
    driver: Option<&'a dyn billium_execution::PaymentDriver<crate::FinancialContext>>,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for Start<'_> {
    const KIND: &'static str = "execution.provider.start.v1";
    const MODULES: &'static [&'static str] = MODULES;
    const CLASS: OperationClass = OperationClass::FrozenIntentCompletion;
    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let op: ProviderOperation = cmd.input().decode()?;
        let root = self.reservation.as_ref().map_err(|p| *p)?;
        let namespace = &self.ctx.namespace;
        let now: String = sqlx::query_scalar(
            "SELECT to_char(clock_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
             FROM billium_execution_capacity WHERE namespace=$1 FOR UPDATE",
        ).bind(namespace).fetch_one(tx.conn()).await.map_err(unavailable)?;
        let action = serde_json::to_value(op.action).map_err(|_| ProblemCode::ValidationInvalid)?;
        let action = action.as_str().ok_or(ProblemCode::ValidationInvalid)?;
        let existing: Option<(String, String, String, i64)> = sqlx::query_as(
            "SELECT id,reservation_ref,action,requested_minor FROM billium_execution_attempt
             WHERE namespace=$1 AND operation_ref=$2",
        )
        .bind(namespace)
        .bind(&op.operation_ref)
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?;
        let created = existing.is_none();
        let attempt_ref = if let Some((id, reservation, stored_action, minor)) = existing {
            if reservation != op.reservation_ref.as_str()
                || stored_action != action
                || minor != op.money.minor
                || op.money.currency != root.intent.money.currency
            {
                return Err(ProblemCode::IdempotencyConflict.into());
            }
            PrefixedUlid::parse(&id).map_err(|_| ProblemCode::LookupUnavailable)?
        } else {
            let session = self
                .ctx
                .financial
                .session
                .as_ref()
                .ok_or(ProblemCode::RecoveryRequired)?;
            let lease = self.lease.as_ref().map_err(|p| *p)?;
            verify_lease(
                lease,
                &root.admission.merchant,
                &root.intent,
                &session.owner_session_ref,
                session.authority_epoch,
                now.parse().map_err(|_| ProblemCode::LookupUnavailable)?,
            )?;
            if !self
                .driver
                .is_some_and(|driver| driver.supports(&root.admission.merchant, op.action))
            {
                return Err(ProblemCode::CapabilityUnsupported.into());
            }
            if op.action == PaymentAction::Refund {
                crate::adapters::financial_runner::admit_modules(
                    tx,
                    MODULES,
                    OperationClass::OriginalOwnerRefund,
                )
                .await?;
            }
            let (capturable, refundable): (i64,i64) = sqlx::query_as(
                "SELECT coalesce(sum(CASE WHEN action='authorize' AND outcome='confirmed' THEN requested_minor
                    WHEN action IN ('capture','void') THEN -requested_minor ELSE 0 END),0)::bigint,
                 coalesce(sum(CASE WHEN action IN ('execute','capture') AND outcome='confirmed' THEN requested_minor
                    WHEN action='refund' THEN -requested_minor ELSE 0 END),0)::bigint
                 FROM billium_execution_attempt WHERE reservation_ref=$1 AND outcome IS DISTINCT FROM 'declined'",
            ).bind(op.reservation_ref.as_str()).fetch_one(tx.conn()).await.map_err(unavailable)?;
            op.validate(
                root,
                ProviderCapacity {
                    capturable,
                    refundable,
                },
            )?;
            let id = with_prefix(cmd.id(), "att")?;
            sqlx::query("INSERT INTO billium_execution_attempt (id,namespace,reservation_ref,operation_ref,action,requested_minor,started_at,request_deadline)
                VALUES ($1,$2,$3,$4,$5,$6,$7::text::timestamptz,$8::text::timestamptz)")
                .bind(id.as_str()).bind(namespace).bind(op.reservation_ref.as_str()).bind(&op.operation_ref)
                .bind(action).bind(op.money.minor).bind(&now).bind(lease.expires_at.to_string()).execute(tx.conn()).await.map_err(unavailable)?;
            id
        };
        let attempt = PaymentAttempt {
            attempt_ref,
            reservation: root.clone(),
            operation: op,
        };
        let publish_permit = if created && root.intent.source_context == SOURCE_CONTEXT {
            crate::adapters::financial_runner::admit_modules(tx, collection::MODULES, Self::CLASS)
                .await?;
            egress::record_permit(tx, self.ctx, cmd, &attempt).await?
        } else {
            false
        };
        let class = if publish_permit {
            "collection.dispatch.permitted.v1"
        } else {
            "execution.provider.started.v1"
        };
        Ok(applied(
            cmd,
            class,
            JsonObject::encode(&attempt)?,
            self.at,
            created,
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

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct OutcomeReceipt<'a> {
    attempt_ref: &'a PrefixedUlid,
    operation: &'a ProviderOperation,
    outcome: ProviderOutcome,
}

struct Finish<'a> {
    attempt: &'a PaymentAttempt,
    outcome: ProviderOutcome,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for Finish<'_> {
    const KIND: &'static str = "execution.provider.finish.v1";
    const MODULES: &'static [&'static str] = MODULES;
    const CLASS: OperationClass = OperationClass::ObservedFactRecording;
    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let attempt = self.attempt;
        let outcome = match self.outcome {
            ProviderOutcome::Confirmed => "confirmed",
            ProviderOutcome::Declined => "declined",
        };
        let changed = sqlx::query(
            "UPDATE billium_execution_attempt SET outcome=$1 WHERE id=$2 AND outcome IS NULL",
        )
        .bind(outcome)
        .bind(attempt.attempt_ref.as_str())
        .execute(tx.conn())
        .await
        .map_err(unavailable)?
        .rows_affected();
        if changed != 1 {
            let stored: Option<String> =
                sqlx::query_scalar("SELECT outcome FROM billium_execution_attempt WHERE id=$1")
                    .bind(attempt.attempt_ref.as_str())
                    .fetch_one(tx.conn())
                    .await
                    .map_err(unavailable)?;
            if stored.as_deref() != Some(outcome) {
                return Err(ProblemCode::RecoveryRequired.into());
            }
        }
        let release = match self.outcome {
            ProviderOutcome::Declined => matches!(
                attempt.operation.action,
                PaymentAction::Authorize | PaymentAction::Execute
            ),
            ProviderOutcome::Confirmed => matches!(
                attempt.operation.action,
                PaymentAction::Void | PaymentAction::Cancel
            ),
        };
        if changed == 1 && release {
            sqlx::query(
                "UPDATE billium_execution_capacity SET held_minor=held_minor-$1
                WHERE namespace=(SELECT namespace FROM billium_execution_attempt WHERE id=$2)",
            )
            .bind(attempt.operation.money.minor)
            .bind(attempt.attempt_ref.as_str())
            .execute(tx.conn())
            .await
            .map_err(unavailable)?;
        }
        let result = OutcomeReceipt {
            attempt_ref: &attempt.attempt_ref,
            operation: &attempt.operation,
            outcome: self.outcome,
        };
        Ok(applied(
            cmd,
            "execution.provider.finished.v1",
            JsonObject::encode(&result)?,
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

impl CommandBus<DispatchPayment> for PgExecution {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;
    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        request: DispatchPayment,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            let command = request.command;
            if request.outcome_id.prefix() != "cmd" || command.id == request.outcome_id {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let scope = [&ctx.financial.scope.installation[..], &ctx.namespace];
            let (cmd, key) = prepare(command.id, &scope, key, &command.input)?;
            let reservation = self
                .execute(ctx, command.input.reservation_ref.clone())
                .await
                .map_err(|p| p.code());
            let lease = match (
                &self.driver,
                &self.writer,
                &ctx.financial.session,
                &reservation,
            ) {
                (Some(_), Some(writer), Some(_), Ok(reservation)) => writer
                    .verify(&ctx.financial, &ctx.namespace, &reservation.intent)
                    .await
                    .map_err(|p| p.code()),
                _ => Err(ProblemCode::RecoveryRequired),
            };
            let expires_at = lease.as_ref().map(|lease| lease.expires_at).ok();
            let candidate = with_prefix(cmd.id(), "att")?;
            let start = Start {
                ctx,
                reservation,
                at: command.at,
                lease,
                driver: self.driver.as_deref(),
            };
            let receipt = PgFinancialRunner::new(self.store.clone(), start)
                .dispatch(&ctx.financial, &key, cmd)
                .await?;
            let ReceiptResult::Accepted { body, .. } = &receipt.result else {
                return Ok(receipt);
            };
            let attempt: PaymentAttempt = body.decode()?;
            let fresh = !receipt.replayed && attempt.attempt_ref == candidate;
            let outcome = if fresh {
                egress::verify_egress(
                    &self.store,
                    self.collection_guard.as_deref(),
                    ctx,
                    &attempt,
                    expires_at,
                )
                .await?;
                self.driver
                    .as_ref()
                    .ok_or(ProblemCode::RecoveryRequired)?
                    .perform(&ctx.financial, &ctx.namespace, &attempt)
                    .await?
            } else {
                let mut tx = self
                    .store
                    .begin_read(&ctx.financial.scope)
                    .await
                    .map_err(problem)?;
                let (stored, due): (Option<String>,bool) = sqlx::query_as(
                    "SELECT outcome,retry_at IS NULL OR retry_at <= clock_timestamp() FROM billium_execution_attempt WHERE id=$1 AND namespace=$2",
                )
                .bind(attempt.attempt_ref.as_str())
                .bind(&ctx.namespace)
                .fetch_one(tx.conn())
                .await
                .map_err(unavailable)?;
                tx.commit().await.map_err(problem)?;
                match stored.as_deref() {
                    Some("confirmed") => ProviderOutcome::Confirmed,
                    Some("declined") => ProviderOutcome::Declined,
                    None if !due => return Err(ProblemCode::RecoveryRequired.into()),
                    None => {
                        let mut tx = self
                            .store
                            .begin_write(&ctx.financial.scope)
                            .await
                            .map_err(problem)?;
                        crate::adapters::financial_runner::admit(
                            &mut tx,
                            &ctx.financial,
                            MODULES,
                            OperationClass::UnknownResolution,
                        )
                        .await?;
                        tx.commit().await.map_err(problem)?;
                        self.driver
                            .as_ref()
                            .ok_or(ProblemCode::RecoveryRequired)?
                            .find(&ctx.financial, &ctx.namespace, &attempt)
                            .await?
                    }
                    _ => return Err(ProblemCode::LookupUnavailable.into()),
                }
            };
            let (cmd, key) = prepare(
                request.outcome_id,
                &scope,
                attempt.attempt_ref.as_str(),
                &attempt,
            )?;
            PgFinancialRunner::new(
                self.store.clone(),
                Finish {
                    attempt: &attempt,
                    outcome,
                    at: command.at,
                },
            )
            .dispatch(&ctx.financial, &key, cmd)
            .await
        })
    }
}
