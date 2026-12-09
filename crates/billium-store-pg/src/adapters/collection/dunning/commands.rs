use billium_collection::{DunningAction, DunningCase, DunningSignal, DunningStatus};
use billium_core::{DecimalId, Money, ProblemCode, UtcTimestamp};
use billium_platform::{AppliedCommand, FinancialCommand, JsonObject, valid_reference};
use serde_json::json;

use super::{ResultCode, json, lock_case, policy, read_step, save_case, unavailable};
use crate::{
    TenantTx,
    adapters::{
        collection::{Mutation, Operation, authority::open_collectible, transaction_time},
        control_receipt::{applied, with_prefix},
    },
};

pub(super) struct Debt {
    pub recipient: String,
    pub balance: Money,
    pub eligible_at: UtcTimestamp,
}

pub(super) async fn debt(
    tx: &mut TenantTx,
    obligation_ref: &str,
    now: UtcTimestamp,
) -> ResultCode<Debt> {
    let (id, recipient, currency, open, eligible_at): (String, String, String, i64, Option<String>) =
        sqlx::query_as(
            "SELECT id, customer_ref, currency, open_minor,
                to_char(greatest(due_at,collection_eligible_at) AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
             FROM billium_obligation WHERE obligation_ref=$1 AND due_at IS NOT NULL FOR UPDATE",
        )
        .bind(obligation_ref)
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .ok_or(ProblemCode::ReferenceUnknown)?;
    let eligible_at: UtcTimestamp = eligible_at
        .ok_or(ProblemCode::OperationFinancialHold)?
        .parse()
        .map_err(|_| ProblemCode::LookupUnavailable)?;
    let minor = if now.inner() < eligible_at.inner() {
        open
    } else {
        open_collectible(tx, &id, now).await?
    };
    Ok(Debt {
        recipient,
        balance: Money::new(
            minor,
            currency
                .parse()
                .map_err(|_| ProblemCode::LookupUnavailable)?,
        ),
        eligible_at,
    })
}

impl Mutation for DunningAction {
    const KIND: &'static str = "collection.dunning.manage.v1";

    async fn apply(
        self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        op: &Operation<'_, Self>,
    ) -> ResultCode<AppliedCommand> {
        let namespace = &op.ctx.namespace;
        let now = transaction_time(tx).await?;
        let (topic, body) = match self {
            Self::RegisterPolicy(input) => {
                input.validate()?;
                let id = with_prefix(cmd.id(), "dpl")?;
                let inserted = sqlx::query(
                    "INSERT INTO billium_collection_dunning_policy (id,namespace,policy_ref,version,body)
                     VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
                )
                .bind(id.as_str()).bind(namespace).bind(&input.policy_ref)
                .bind(input.version.get()).bind(json(&input)?)
                .execute(tx.conn()).await.map_err(unavailable)?;
                if inserted.rows_affected() != 1 {
                    return Err(ProblemCode::IdempotencyConflict);
                }
                (
                    "collection.dunning_policy.registered.v1",
                    json!({"policyVersionRef": id, "policy": input}),
                )
            }
            Self::OpenCase(input) => {
                let policy = policy(tx, namespace, &input.policy_version_ref).await?;
                let debt = debt(tx, &input.obligation_ref, now).await?;
                policy.check_balance(debt.balance)?;
                let next_attempt_at = policy.schedule(1, debt.eligible_at, debt.eligible_at)?;
                if next_attempt_at.is_none()
                    || now.inner() > policy.deadline(debt.eligible_at)?.inner()
                {
                    return Err(ProblemCode::OperationFinancialHold);
                }
                let case = DunningCase {
                    case_ref: with_prefix(cmd.id(), "dnc")?,
                    obligation_ref: input.obligation_ref,
                    policy_version_ref: input.policy_version_ref,
                    revision: DecimalId::new(1).map_err(|_| ProblemCode::LookupUnavailable)?,
                    status: DunningStatus::Open,
                    step_no: 1,
                    eligible_at: debt.eligible_at,
                    next_attempt_at,
                };
                let inserted = sqlx::query(
                    "INSERT INTO billium_collection_dunning_case (id,namespace,obligation_ref,policy_id,body)
                     VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
                ).bind(case.case_ref.as_str()).bind(namespace).bind(&case.obligation_ref)
                    .bind(case.policy_version_ref.as_str()).bind(json(&case)?)
                    .execute(tx.conn()).await.map_err(unavailable)?;
                if inserted.rows_affected() != 1 {
                    return Err(ProblemCode::IdempotencyConflict);
                }
                ("collection.dunning_case.opened.v1", json!({"case": case}))
            }
            Self::MigratePolicy(input) => {
                let mut case = lock_case(tx, namespace, &input.case_ref).await?;
                case.expect_revision(input.expected_revision)?;
                require_idle(tx, namespace, &case).await?;
                let current = policy(tx, namespace, &case.policy_version_ref).await?;
                let target = policy(tx, namespace, &input.policy_version_ref).await?;
                let balance = debt(tx, &case.obligation_ref, now).await?.balance;
                target.check_balance(balance)?;
                if current.policy_ref != target.policy_ref || target.version <= current.version {
                    return Err(ProblemCode::ValidationInvalid);
                }
                let next = target
                    .schedule(case.step_no, now, case.eligible_at)?
                    .ok_or(ProblemCode::OperationFinancialHold)?;
                let previous =
                    std::mem::replace(&mut case.policy_version_ref, input.policy_version_ref);
                case.next_attempt_at = Some(next);
                save_case(tx, &mut case).await?;
                (
                    "collection.dunning_case.policy_migrated.v1",
                    json!({"case": case, "previousPolicyVersionRef": previous}),
                )
            }
            Self::Intervene(input) => {
                let mut case = lock_case(tx, namespace, &input.case_ref).await?;
                case.expect_revision(input.expected_revision)?;
                require_idle(tx, namespace, &case).await?;
                if !valid_reference(&input.evidence_ref) || !valid_reference(&input.reason) {
                    return Err(ProblemCode::ValidationInvalid);
                }
                let policy = policy(tx, namespace, &case.policy_version_ref).await?;
                case.intervene(input.action.clone(), &policy, now)?;
                save_case(tx, &mut case).await?;
                (
                    "collection.manual_intervention.applied.v1",
                    json!({
                        "case": case, "intervention": input, "signalKind": DunningSignal::ManualIntervention
                    }),
                )
            }
        };
        applied(cmd, topic, JsonObject::encode(&body)?, now, true)
    }
}

async fn require_idle(tx: &mut TenantTx, namespace: &str, case: &DunningCase) -> ResultCode<()> {
    if !matches!(case.status, DunningStatus::Open | DunningStatus::Paused)
        || read_step(tx, namespace, &case.case_ref, case.step_no)
            .await?
            .is_some()
    {
        return Err(ProblemCode::OperationNotCancellable);
    }
    Ok(())
}
