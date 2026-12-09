mod commands;
mod work;

use super::{ExecutionContext, applied, prepare, problem, unavailable, with_prefix};
use crate::{FinancialContext, PgFinancialRunner, PgStore, TenantTx};
use billium_core::{PrefixedUlid, ProblemCode};
use billium_execution::{FiscalDriver, FiscalIntentView};
use billium_platform::JsonObject;
use billium_ports::{PortFuture, SemanticQuery};
use std::sync::Arc;

const MODULES: &[&str] = &["platform", "execution"];

/// Fiscal command bus and scoped read model for an installed execution host.
#[derive(Clone)]
pub struct PgFiscal {
    store: PgStore,
    driver: Arc<dyn FiscalDriver<FinancialContext>>,
}

impl PgFiscal {
    /// Bind the restricted pool and the host fiscal SPI.
    pub fn new(store: PgStore, driver: Arc<dyn FiscalDriver<FinancialContext>>) -> Self {
        Self { store, driver }
    }
}

fn view((body, outcome): (String, String)) -> Result<FiscalIntentView, ProblemCode> {
    Ok(FiscalIntentView {
        intent: JsonObject::parse(body.as_bytes())?.decode()?,
        outcome: JsonObject::parse(outcome.as_bytes())?.decode()?,
    })
}

async fn read(
    tx: &mut TenantTx,
    namespace: &str,
    id: &PrefixedUlid,
    lock: bool,
) -> Result<Option<FiscalIntentView>, ProblemCode> {
    let sql = if lock {
        "SELECT body,outcome FROM billium_fiscal_intent WHERE namespace=$1 AND id=$2 FOR UPDATE"
    } else {
        "SELECT body,outcome FROM billium_fiscal_intent WHERE namespace=$1 AND id=$2"
    };
    sqlx::query_as(sql)
        .bind(namespace)
        .bind(id.as_str())
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .map(view)
        .transpose()
}

impl SemanticQuery<PrefixedUlid> for PgFiscal {
    type Context = ExecutionContext;
    type Output = Option<FiscalIntentView>;

    fn execute<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        id: PrefixedUlid,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_read(&ctx.financial.scope)
                .await
                .map_err(problem)?;
            let result = read(&mut tx, &ctx.namespace, &id, false).await?;
            tx.commit().await.map_err(problem)?;
            Ok(result)
        })
    }
}
