mod commands;
mod work;

use std::sync::Arc;

use billium_collection::{
    CollectionNotificationPort, DunningAction, DunningCase, DunningCaseView, DunningPolicy,
    DunningStep, ReadDunningCase,
};
use billium_core::{DecimalId, PrefixedUlid, ProblemCode};
use billium_execution::ExecutionCommand;
use billium_platform::{CommandReceipt, JsonObject};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};

use super::{
    ExecutionContext, FinancialContext, Mutation, PgStore, TenantTx, dispatch_mutation, unavailable,
};
use crate::adapters::query::problem;

/// Installed dunning command bus, due worker and scoped result reader.
pub struct PgDunning {
    store: PgStore,
    notifications: Arc<dyn CollectionNotificationPort<FinancialContext>>,
}

impl PgDunning {
    /// Bind the restricted store and the host's idempotent collection transport.
    pub fn new(
        store: PgStore,
        notifications: Arc<dyn CollectionNotificationPort<FinancialContext>>,
    ) -> Self {
        Self {
            store,
            notifications,
        }
    }

    async fn mutate<C: Mutation + serde::de::DeserializeOwned>(
        &self,
        ctx: &ExecutionContext,
        key: &str,
        command: ExecutionCommand<C>,
    ) -> Result<CommandReceipt, billium_core::ProblemDetails> {
        dispatch_mutation(
            &self.store,
            ctx,
            key,
            command,
            Err(ProblemCode::RecoveryRequired),
        )
        .await
    }
}

impl CommandBus<ExecutionCommand<DunningAction>> for PgDunning {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        command: ExecutionCommand<DunningAction>,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            if !ctx.manage {
                return Err(ProblemCode::AuthDenied.into());
            }
            self.mutate(ctx, key, command).await
        })
    }
}

impl SemanticQuery<ReadDunningCase> for PgDunning {
    type Context = ExecutionContext;
    type Output = Option<DunningCaseView>;

    fn execute<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        query: ReadDunningCase,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            if !ctx.manage {
                return Err(ProblemCode::AuthDenied.into());
            }
            let mut tx = self
                .store
                .begin_read(&ctx.financial.scope)
                .await
                .map_err(problem)?;
            let Some(case) = read_case(&mut tx, &ctx.namespace, &query.case_ref, false).await?
            else {
                return Ok(None);
            };
            let step = match query.step_no {
                Some(number) => read_step(&mut tx, &ctx.namespace, &case.case_ref, number).await?,
                None => None,
            };
            tx.commit().await.map_err(problem)?;
            Ok(Some(DunningCaseView { case, step }))
        })
    }
}

type ResultCode<T> = Result<T, ProblemCode>;

fn json<T: serde::Serialize>(value: &T) -> ResultCode<String> {
    JsonObject::encode(value)?.canonical()
}

fn decode<T: serde::de::DeserializeOwned>(body: String) -> ResultCode<T> {
    JsonObject::parse(body.as_bytes())?.decode()
}

async fn read_case(
    tx: &mut TenantTx,
    namespace: &str,
    id: &PrefixedUlid,
    lock: bool,
) -> ResultCode<Option<DunningCase>> {
    let sql = if lock {
        "SELECT body FROM billium_collection_dunning_case WHERE id=$1 AND namespace=$2 FOR UPDATE"
    } else {
        "SELECT body FROM billium_collection_dunning_case WHERE id=$1 AND namespace=$2"
    };
    sqlx::query_scalar(sql)
        .bind(id.as_str())
        .bind(namespace)
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .map(decode)
        .transpose()
}

async fn lock_case(
    tx: &mut TenantTx,
    namespace: &str,
    id: &PrefixedUlid,
) -> ResultCode<DunningCase> {
    read_case(tx, namespace, id, true)
        .await?
        .ok_or(ProblemCode::ReferenceUnknown)
}

async fn policy(
    tx: &mut TenantTx,
    namespace: &str,
    id: &PrefixedUlid,
) -> ResultCode<DunningPolicy> {
    let body = sqlx::query_scalar(
        "SELECT body FROM billium_collection_dunning_policy WHERE id=$1 AND namespace=$2",
    )
    .bind(id.as_str())
    .bind(namespace)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::ReferenceUnknown)?;
    decode(body)
}

async fn save_case(tx: &mut TenantTx, case: &mut DunningCase) -> ResultCode<()> {
    case.revision = case
        .revision
        .get()
        .checked_add(1)
        .and_then(|n| DecimalId::new(n).ok())
        .ok_or(ProblemCode::LookupUnavailable)?;
    sqlx::query("UPDATE billium_collection_dunning_case SET policy_id=$2,body=$3 WHERE id=$1")
        .bind(case.case_ref.as_str())
        .bind(case.policy_version_ref.as_str())
        .bind(json(case)?)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
    Ok(())
}

async fn read_step(
    tx: &mut TenantTx,
    namespace: &str,
    id: &PrefixedUlid,
    step_no: u32,
) -> ResultCode<Option<DunningStep>> {
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT message,to_char(delivered_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM billium_collection_step WHERE case_id=$1 AND namespace=$2 AND step_no=$3",
    )
    .bind(id.as_str()).bind(namespace).bind(step_number(step_no)?)
    .fetch_optional(tx.conn()).await.map_err(unavailable)?;
    row.map(|(body, delivered)| {
        Ok(DunningStep {
            message: decode(body)?,
            delivered_at: delivered
                .map(|value| value.parse())
                .transpose()
                .map_err(|_| ProblemCode::LookupUnavailable)?,
        })
    })
    .transpose()
}

fn step_number(number: u32) -> ResultCode<i32> {
    i32::try_from(number).map_err(|_| ProblemCode::ValidationInvalid)
}
