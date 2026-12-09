use billium_platform::{JsonObject, commercial_capabilities};
use billium_ports::{PortFuture, SemanticQuery};
use billium_rating::{StrategyId, StrategyRegistry};
use billium_schedule::ReadCommercialCapabilities;

use super::super::{query::problem, receipt::unavailable};
use super::PgSchedule;
use crate::TenantScope;

impl SemanticQuery<ReadCommercialCapabilities> for PgSchedule {
    type Context = TenantScope;
    type Output = JsonObject;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        _: ReadCommercialCapabilities,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let modules: Vec<String> = sqlx::query_scalar(
                "SELECT module_id FROM billium_module_state WHERE state='accepting'
                   AND module_id IN ('platform','usage','rating','schedule','ledger')",
            )
            .fetch_all(tx.conn())
            .await
            .map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            let (_, installation, _, environment) = scope.parts();
            Ok(commercial_capabilities(
                installation,
                environment,
                &modules,
                StrategyRegistry::CAPABILITIES.contains(&(StrategyId::PerUnit, 2)),
            )?)
        })
    }
}
