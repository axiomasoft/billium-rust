use super::reconciliation_event::certified_event;
use super::{ExecutionContext, PgExecution, applied, prepare, problem, unavailable, with_prefix};
use crate::{PgFinancialRunner, TenantTx};
use billium_core::{Money, ProblemCode, UtcTimestamp};
use billium_execution::{
    DispatchWindow, ExecutionCommand, PaymentAction, PaymentAttempt, ProviderOperation,
    ReadReconciliation, ReconciliationPage, ReconciliationState, Reservation, ReviewPage,
};
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
    JsonObject, OperationClass, valid_reference,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use sqlx::Row;

pub(super) const MODULES: &[&str] = &["execution", "platform", "ledger"];

fn stamp(value: String) -> Result<UtcTimestamp, ProblemCode> {
    value.parse().map_err(|_| ProblemCode::LookupUnavailable)
}

async fn read(
    tx: &mut TenantTx,
    namespace: &str,
    query: ReadReconciliation,
) -> Result<ReconciliationState, ProblemCode> {
    let row = sqlx::query("SELECT (a.retry_at IS NULL OR a.retry_at <= clock_timestamp()) AS due,a.operation_ref,a.action,a.requested_minor,a.outcome,r.body,p.review_body,rpl.grant_body,
        to_char(a.started_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS started,
        to_char(greatest(a.request_deadline,a.replay_deadline) AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS deadline
        FROM billium_execution_attempt a JOIN billium_execution_reservation r ON r.id=a.reservation_ref
        LEFT JOIN billium_execution_recon_page p ON p.id=a.last_review_ref
        LEFT JOIN billium_execution_original_replay rpl ON rpl.id=a.last_replay_ref
        WHERE a.namespace=$1 AND a.id=$2")
        .bind(namespace).bind(query.0.as_str()).fetch_optional(tx.conn()).await.map_err(unavailable)?
        .ok_or(ProblemCode::ReferenceUnknown)?;
    let reservation: Reservation =
        JsonObject::parse(row.get::<&str, _>("body").as_bytes())?.decode()?;

    let operation = ProviderOperation {
        reservation_ref: reservation.reservation_ref.clone(),
        operation_ref: row.get("operation_ref"),
        action: serde_json::from_value(serde_json::Value::String(row.get("action")))
            .map_err(|_| ProblemCode::LookupUnavailable)?,
        money: Money::new(
            row.get("requested_minor"),
            reservation.intent.money.currency,
        ),
    };
    let window = match (
        row.get::<Option<String>, _>("started"),
        row.get::<Option<String>, _>("deadline"),
    ) {
        (Some(start), Some(end)) => Some(DispatchWindow {
            started_at: stamp(start)?,
            deadline: stamp(end)?,
        }),
        (None, None) => None,
        _ => return Err(ProblemCode::LookupUnavailable),
    };
    let outcome = row
        .get::<Option<String>, _>("outcome")
        .map(|outcome| {
            serde_json::from_value(serde_json::Value::String(outcome))
                .map_err(|_| ProblemCode::LookupUnavailable)
        })
        .transpose()?;
    let review = row
        .get::<Option<&str>, _>("review_body")
        .map(|body| JsonObject::parse(body.as_bytes())?.decode())
        .transpose()?;
    let latest_replay = row
        .get::<Option<&str>, _>("grant_body")
        .map(|body| JsonObject::parse(body.as_bytes())?.decode())
        .transpose()?;
    Ok(ReconciliationState {
        retry_due: row.get("due"),
        latest_replay,
        attempt: PaymentAttempt {
            attempt_ref: query.0,
            operation,
            reservation,
        },
        window,
        outcome,
        review,
    })
}

impl SemanticQuery<ReadReconciliation> for PgExecution {
    type Context = ExecutionContext;
    type Output = ReconciliationState;
    fn execute<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        query: ReadReconciliation,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_read(&ctx.financial.scope)
                .await
                .map_err(problem)?;
            let state = read(&mut tx, &ctx.namespace, query).await?;
            tx.commit().await.map_err(problem)?;
            Ok(state)
        })
    }
}

/// Serialize callback, lookup, review and replay on the same original attempt.
pub(super) async fn lock_due(
    tx: &mut TenantTx,
    namespace: &str,
    original: &ReconciliationState,
) -> Result<UtcTimestamp, ProblemCode> {
    let id = &original.attempt.attempt_ref;
    let (due, now): (bool, String) = sqlx::query_as(
        "SELECT retry_at IS NULL OR retry_at <= clock_timestamp(),
        to_char(clock_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
        FROM billium_execution_attempt WHERE namespace=$1 AND id=$2 FOR UPDATE",
    )
    .bind(namespace)
    .bind(id.as_str())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::ReferenceUnknown)?;
    let current = read(tx, namespace, ReadReconciliation(id.clone())).await?;
    if !due
        || current.outcome.is_some()
        || current.window != original.window
        || current.latest_replay != original.latest_replay
        || current.review.as_ref().map(|r| &r.review_ref)
            != original.review.as_ref().map(|r| &r.review_ref)
    {
        return Err(ProblemCode::RecoveryRequired);
    }
    stamp(now)
}

struct Review<'a> {
    ctx: &'a ExecutionContext,
    original: ReconciliationState,
    page: Result<ReconciliationPage, ProblemCode>,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for Review<'_> {
    const KIND: &'static str = "execution.reconciliation.review.v1";
    const MODULES: &'static [&'static str] = MODULES;
    const CLASS: OperationClass = OperationClass::UnknownResolution;
    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let request: ReviewPage = cmd.input().decode()?;
        let original = &self.original;
        let prior = original.review.as_ref();
        let now = lock_due(tx, &self.ctx.namespace, original).await?;
        if prior.map(|r| &r.review_ref) != request.previous_review.as_ref() {
            return Err(ProblemCode::RecoveryRequired.into());
        }
        let page = self.page.as_ref().map_err(|p| *p)?;
        let repair = page.review(
            original,
            with_prefix(cmd.id(), "rev")?,
            request.archive_ref,
            now,
        )?;
        let certified = repair.certificate_ref.is_some();
        let body = JsonObject::encode(&repair)?;
        let inserted = sqlx::query(
            "INSERT INTO billium_execution_recon_page
            (id,namespace,attempt_ref,archive_ref,page_body,review_body) VALUES ($1,$2,$3,$4,$5,$6)
            ON CONFLICT DO NOTHING",
        )
        .bind(repair.review_ref.as_str())
        .bind(&self.ctx.namespace)
        .bind(repair.attempt_ref.as_str())
        .bind(&repair.archive_ref)
        .bind(JsonObject::encode(page)?.canonical()?)
        .bind(body.canonical()?)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?
        .rows_affected();
        if inserted != 1 {
            return Err(ProblemCode::IdempotencyConflict.into());
        }
        sqlx::query("UPDATE billium_execution_attempt SET last_review_ref=$2,retry_at=$3::text::timestamptz,
            outcome=CASE WHEN $4 THEN 'declined' ELSE outcome END WHERE id=$1")
            .bind(repair.attempt_ref.as_str()).bind(repair.review_ref.as_str())
            .bind(repair.retry_at.map(|v| v.to_string())).bind(certified)
            .execute(tx.conn()).await.map_err(unavailable)?;
        if certified
            && matches!(
                original.attempt.operation.action,
                PaymentAction::Execute | PaymentAction::Authorize
            )
        {
            sqlx::query(
                "UPDATE billium_execution_capacity SET held_minor=held_minor-$1 WHERE namespace=$2",
            )
            .bind(original.attempt.operation.money.minor)
            .bind(&self.ctx.namespace)
            .execute(tx.conn())
            .await
            .map_err(unavailable)?;
        }
        let mut result = applied(
            cmd,
            "execution.reconciliation.reviewed.v1",
            body,
            self.at,
            !certified,
        )?;
        if let Some(cert) = page.certificate.as_ref().filter(|_| certified) {
            result.events.push(certified_event(
                cmd,
                &self.ctx.financial.scope,
                &original.attempt,
                cert,
            )?);
        }
        Ok(result)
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

impl CommandBus<ExecutionCommand<ReviewPage>> for PgExecution {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;
    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        request: ExecutionCommand<ReviewPage>,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            if !valid_reference(&request.input.archive_ref) {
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
            let page = match &self.absence {
                Some(host) if original.retry_due && original.outcome.is_none() => host
                    .verify_page(
                        &ctx.financial,
                        &ctx.namespace,
                        &original,
                        &request.input.archive_ref,
                    )
                    .await
                    .map_err(|p| p.code()),
                _ => Err(ProblemCode::RecoveryRequired),
            };
            PgFinancialRunner::new(
                self.store.clone(),
                Review {
                    ctx,
                    original,
                    page,
                    at: request.at,
                },
            )
            .dispatch(&ctx.financial, &key, cmd)
            .await
        })
    }
}
