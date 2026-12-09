mod authority;
mod consent;
mod dunning;
pub use dunning::PgDunning;
pub(super) mod egress;

use std::sync::Arc;

use billium_collection::{
    CollectionAction, CollectionConsentGuard, ConsentKey, HostConsentAuthority,
};
use billium_core::{ProblemCode, UtcTimestamp};
use billium_execution::ExecutionCommand;
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
    OperationClass, valid_reference,
};
use billium_ports::{CommandBus, PortFuture};
use serde::Serialize;

use super::{control_receipt::prepare, execution::ExecutionContext, receipt::unavailable};
use crate::{FinancialContext, PgFinancialRunner, PgStore, TenantTx};

pub(super) const MODULES: &[&str] = &["collection", "execution", "ledger", "platform"];
type Host = dyn CollectionConsentGuard<FinancialContext>;

/// Production collection command bus. It uses the same restricted runtime
/// store and host guard as the execution egress adapter.
pub struct PgCollection {
    store: PgStore,
    host: Arc<Host>,
}

impl PgCollection {
    /// Bind an installed collection host and scoped PostgreSQL store.
    pub fn new(store: PgStore, host: Arc<Host>) -> Self {
        Self { store, host }
    }
}

trait Mutation: Serialize + Send + Sync {
    const KIND: &'static str;
    const CLASS: OperationClass = OperationClass::NewIntent;
    fn apply(
        self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        op: &Operation<'_, Self>,
    ) -> impl Future<Output = Result<AppliedCommand, ProblemCode>> + Send
    where
        Self: Sized;
}

struct Operation<'a, C> {
    ctx: &'a ExecutionContext,
    at: UtcTimestamp,
    host: Result<HostConsentAuthority, ProblemCode>,
    input: std::marker::PhantomData<C>,
}

impl<C: Mutation + serde::de::DeserializeOwned> FinancialOperation<TenantTx> for Operation<'_, C> {
    const KIND: &'static str = C::KIND;
    const MODULES: &'static [&'static str] = MODULES;
    const CLASS: OperationClass = C::CLASS;

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        Ok(cmd.input().decode::<C>()?.apply(tx, cmd, self).await?)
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

impl CommandBus<ExecutionCommand<CollectionAction>> for PgCollection {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        request: ExecutionCommand<CollectionAction>,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            let ExecutionCommand { id, at, input } = request;
            if !ctx.manage
                && matches!(
                    &input,
                    CollectionAction::Bind(_) | CollectionAction::Revoke(_)
                )
            {
                return Err(ProblemCode::AuthDenied.into());
            }
            let no_host = Err(ProblemCode::RecoveryRequired);
            match input {
                CollectionAction::Bind(input) => {
                    dispatch_mutation(
                        &self.store,
                        ctx,
                        key,
                        ExecutionCommand {
                            id,
                            at,
                            input: *input,
                        },
                        no_host,
                    )
                    .await
                }
                CollectionAction::Revoke(input) => {
                    dispatch_mutation(
                        &self.store,
                        ctx,
                        key,
                        ExecutionCommand { id, at, input },
                        no_host,
                    )
                    .await
                }
                CollectionAction::Authorize(input) => {
                    let host = host_authority(Some(self.host.as_ref()), ctx, &input.key).await;
                    dispatch_mutation(
                        &self.store,
                        ctx,
                        key,
                        ExecutionCommand { id, at, input },
                        host,
                    )
                    .await
                }
            }
        })
    }
}

async fn dispatch_mutation<C: Mutation + serde::de::DeserializeOwned>(
    store: &PgStore,
    ctx: &ExecutionContext,
    key: &str,
    request: ExecutionCommand<C>,
    host: Result<HostConsentAuthority, ProblemCode>,
) -> Result<CommandReceipt, billium_core::ProblemDetails> {
    let (cmd, key) = prepare(
        request.id,
        &[ctx.financial.scope.parts().1, &ctx.namespace],
        key,
        &request.input,
    )?;
    let op = Operation::<C> {
        ctx,
        at: request.at,
        host,
        input: std::marker::PhantomData,
    };
    PgFinancialRunner::new(store.clone(), op)
        .dispatch(&ctx.financial, &key, cmd)
        .await
}

async fn host_authority(
    host: Option<&Host>,
    ctx: &ExecutionContext,
    key: &ConsentKey,
) -> Result<HostConsentAuthority, ProblemCode> {
    if !valid_reference(&key.billing_account_ref) || !valid_reference(&key.consent_ref) {
        return Err(ProblemCode::ValidationInvalid);
    }
    host.ok_or(ProblemCode::RecoveryRequired)?
        .current_authority(&ctx.financial, key)
        .await
        .map_err(|p| p.code())
}

async fn transaction_time(tx: &mut TenantTx) -> Result<UtcTimestamp, ProblemCode> {
    let now: String = sqlx::query_scalar(
        "SELECT to_char(clock_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
    )
    .fetch_one(tx.conn())
    .await
    .map_err(unavailable)?;
    now.parse().map_err(|_| ProblemCode::LookupUnavailable)
}
