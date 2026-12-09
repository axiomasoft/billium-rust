use billium_core::UtcTimestamp;
use billium_ledger::prepare_command;
use billium_platform::{CommandReceipt, FinancialOperation};
use billium_ports::CommandBus;
use billium_store_pg::{FinancialContext, PgFinancialRunner, PgStore, ReceivableHandler, TenantTx};
use serde::Serialize;
use std::error::Error;

use super::ledger_fixture::id;
pub(super) struct Ledger {
    pub(super) store: PgStore,
    pub(super) ctx: FinancialContext,
    pub(super) at: UtcTimestamp,
}

impl Ledger {
    pub(super) async fn dispatch<C: Serialize>(
        &self,
        n: u64,
        key: &str,
        input: &C,
    ) -> Result<CommandReceipt, Box<dyn Error>>
    where
        ReceivableHandler<C>: FinancialOperation<TenantTx>,
    {
        PgFinancialRunner::new(self.store.clone(), ReceivableHandler::<C>::new(self.at))
            .dispatch(&self.ctx, key, prepare_command(id(n)?, input)?)
            .await
            .map_err(|p| format!("{key}: {}", p.title).into())
    }
}
