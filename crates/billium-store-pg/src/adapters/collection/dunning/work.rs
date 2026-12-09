use billium_collection::{
    CollectionNotification, DunningSignal, DunningStatus, RunDunningStep, add_seconds,
};
use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_execution::ExecutionCommand;
use billium_platform::{
    AppliedCommand, CommandReceipt, FinancialCommand, JsonObject, OperationClass, ReceiptResult,
    valid_reference,
};
use billium_ports::{CommandBus, PortFuture};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    PgDunning, ResultCode, json, lock_case, policy, read_step, save_case, step_number, unavailable,
};
use crate::{
    ExecutionContext, TenantTx,
    adapters::{
        collection::{Mutation, Operation, transaction_time},
        control_receipt::{applied, with_prefix},
        query::problem,
    },
};

const LEASE_SECONDS: u32 = 30;

#[derive(Serialize, Deserialize)]
struct Claim {
    case_ref: PrefixedUlid,
    at: UtcTimestamp,
}

#[derive(Serialize, Deserialize)]
struct Finish {
    case_ref: PrefixedUlid,
    message_id: PrefixedUlid,
    lease_id: PrefixedUlid,
}

impl CommandBus<RunDunningStep> for PgDunning {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        run: RunDunningStep,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            if !ctx.manage {
                return Err(ProblemCode::AuthDenied.into());
            }
            if run.claim_id.prefix() != "cmd"
                || run.completion_id.prefix() != "cmd"
                || run.claim_id == run.completion_id
                || !valid_reference(key)
            {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let claim = self
                .mutate(
                    ctx,
                    key,
                    ExecutionCommand {
                        id: run.claim_id,
                        at: run.at,
                        input: Claim {
                            case_ref: run.case_ref,
                            at: run.at,
                        },
                    },
                )
                .await?;
            let ReceiptResult::Accepted { body, .. } = &claim.result else {
                return Ok(claim);
            };
            let message: CollectionNotification = body.decode()?;
            if claim.replayed {
                let mut tx = self
                    .store
                    .begin_read(&ctx.financial.scope)
                    .await
                    .map_err(problem)?;
                let step =
                    read_step(&mut tx, &ctx.namespace, &message.case_ref, message.step_no).await?;
                tx.commit().await.map_err(problem)?;
                if !step.is_some_and(|step| step.delivered_at.is_some()) {
                    return Err(ProblemCode::RecoveryRequired.into());
                }
            } else {
                self.notifications.deliver(&ctx.financial, &message).await?;
            }
            self.mutate(
                ctx,
                key,
                ExecutionCommand {
                    id: run.completion_id,
                    at: run.at,
                    input: Finish {
                        case_ref: message.case_ref,
                        message_id: message.message_id,
                        lease_id: claim.id,
                    },
                },
            )
            .await
        })
    }
}

impl Mutation for Claim {
    const KIND: &'static str = "collection.work.claim.v1";

    async fn apply(
        self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        op: &Operation<'_, Self>,
    ) -> ResultCode<AppliedCommand> {
        let namespace = &op.ctx.namespace;
        let case = lock_case(tx, namespace, &self.case_ref).await?;
        let now = transaction_time(tx).await?;
        let policy = policy(tx, namespace, &case.policy_version_ref).await?;
        if case.status != DunningStatus::Open
            || self.at.inner() > now.inner()
            || case
                .next_attempt_at
                .is_none_or(|due| due.inner() > self.at.inner())
            || now.inner() > policy.deadline(case.eligible_at)?.inner()
        {
            return Err(ProblemCode::OperationFinancialHold);
        }
        let debt = super::commands::debt(tx, &case.obligation_ref, now).await?;
        if now.inner() < debt.eligible_at.inner() {
            return Err(ProblemCode::OperationFinancialHold);
        }
        policy.check_balance(debt.balance)?;
        let until = add_seconds(now, LEASE_SECONDS)?;
        let step_no = step_number(case.step_no)?;
        let message = if let Some(step) =
            read_step(tx, namespace, &case.case_ref, case.step_no).await?
        {
            let changed = sqlx::query(
                "UPDATE billium_collection_step SET lease_id=$2,lease_until=$3::text::timestamptz
                 WHERE id=$1 AND delivered_at IS NULL AND lease_until <= clock_timestamp()",
            )
            .bind(step.message.message_id.as_str())
            .bind(cmd.id().as_str())
            .bind(until.to_string())
            .execute(tx.conn())
            .await
            .map_err(unavailable)?;
            if changed.rows_affected() != 1 {
                return Err(ProblemCode::IdempotencyInFlight);
            }
            step.message
        } else {
            let definition = policy
                .step(case.step_no)
                .ok_or(ProblemCode::LookupUnavailable)?;
            let message = CollectionNotification {
                message_id: with_prefix(cmd.id(), "ntf")?,
                case_ref: case.case_ref,
                step_no: case.step_no,
                template_ref: definition.template_ref.clone(),
                template_revision: definition.template_revision.clone(),
                channel: definition.channel,
                recipient_ref: debt.recipient,
                outstanding: debt.balance,
            };
            sqlx::query(
                "INSERT INTO billium_collection_step (id,namespace,case_id,step_no,message,lease_id,lease_until)
                 VALUES ($1,$2,$3,$4,$5,$6,$7::text::timestamptz)",
            ).bind(message.message_id.as_str()).bind(namespace).bind(message.case_ref.as_str())
                .bind(step_no).bind(json(&message)?).bind(cmd.id().as_str()).bind(until.to_string())
                .execute(tx.conn()).await.map_err(unavailable)?;
            message
        };
        applied(
            cmd,
            "collection.work.claimed.v1",
            JsonObject::encode(&message)?,
            now,
            false,
        )
    }
}

impl Mutation for Finish {
    const KIND: &'static str = "collection.work.finish.v1";
    const CLASS: OperationClass = OperationClass::FrozenIntentCompletion;

    async fn apply(
        self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        op: &Operation<'_, Self>,
    ) -> ResultCode<AppliedCommand> {
        let namespace = &op.ctx.namespace;
        let mut case = lock_case(tx, namespace, &self.case_ref).await?;
        let now = transaction_time(tx).await?;
        let changed = sqlx::query(
            "UPDATE billium_collection_step SET delivered_at=$5::text::timestamptz
             WHERE id=$1 AND case_id=$2 AND step_no=$3 AND lease_id=$4
               AND delivered_at IS NULL AND lease_until > clock_timestamp()",
        )
        .bind(self.message_id.as_str())
        .bind(case.case_ref.as_str())
        .bind(step_number(case.step_no)?)
        .bind(self.lease_id.as_str())
        .bind(now.to_string())
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
        if changed.rows_affected() != 1 {
            return Err(ProblemCode::RecoveryRequired);
        }
        let policy = policy(tx, namespace, &case.policy_version_ref).await?;
        let delivered_step = case.step_no;
        let next = case.step_no + 1;
        case.next_attempt_at = policy.schedule(next, now, case.eligible_at)?;
        if case.next_attempt_at.is_some() {
            case.step_no = next;
        } else {
            case.status = DunningStatus::Exhausted;
        }
        save_case(tx, &mut case).await?;
        applied(
            cmd,
            "collection.notification.delivered.v1",
            JsonObject::encode(&json!({
                "caseRef": case.case_ref,
                "stepNo": delivered_step,
                "messageId": self.message_id,
                "deliveredAt": now,
                "signalKind": DunningSignal::CustomerActionRequired
            }))?,
            now,
            true,
        )
    }
}
