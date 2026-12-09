mod aggregate;
pub(super) use aggregate::lock_series;
mod fact;
mod source;

use billium_core::{ProblemCode, ProblemDetails};
use billium_platform::{CommandReceipt, FinancialCommand, OperationClass};
use billium_usage::{MetricReducerRegistry, UsageAttribution};

use super::{
    financial_runner::admit_modules, module_lifecycle::module_barrier,
    publication::checked_destinations, query::problem, receipt::claim,
};
use crate::{PgStore, TenantScope, TenantTx};

/// Host-authenticated seller and source authority for administrative usage intake.
pub struct UsageContext {
    /// Tenant and seller admitted by the host.
    pub scope: TenantScope,
    /// Source authorities granted by the host.
    pub sources: Vec<String>,
}

impl UsageContext {
    fn authorize(&self, seller: &str, source: &str) -> Result<(), ProblemCode> {
        if self.scope.seller == seller && self.sources.iter().any(|allowed| allowed == source) {
            Ok(())
        } else {
            Err(ProblemCode::AuthDenied)
        }
    }
}

/// Production usage CommandBus and SemanticQuery over scoped PostgreSQL.
pub struct PgUsage<A> {
    store: PgStore,
    attribution: A,
    reducers: MetricReducerRegistry,
    event_destinations: Vec<String>,
}

impl<A: UsageAttribution<TenantScope>> PgUsage<A> {
    /// Bind the restricted store and the host's immutable lookup port.
    pub fn new(store: PgStore, attribution: A) -> Self {
        Self {
            store,
            attribution,
            reducers: MetricReducerRegistry::default(),
            event_destinations: Vec::new(),
        }
    }

    /// Bind an extended registry, including implementations for historical versions.
    pub fn with_reducers(mut self, reducers: MetricReducerRegistry) -> Self {
        self.reducers = reducers;
        self
    }

    /// Register destinations for the usage publications.
    pub fn with_event_destinations(
        mut self,
        destinations: Vec<String>,
    ) -> Result<Self, ProblemCode> {
        self.event_destinations = checked_destinations(destinations)?;
        Ok(self)
    }

    async fn claim(
        &self,
        scope: &TenantScope,
        kind: &str,
        key: &str,
        command: &FinancialCommand,
    ) -> Result<(TenantTx, Option<CommandReceipt>), ProblemDetails> {
        let mut tx = self.store.begin_write(scope).await.map_err(problem)?;
        let replay = claim(&mut tx, kind, key, command).await?;
        if replay.is_none() {
            module_barrier(&mut tx, false).await?;
            admit_modules(&mut tx, &["platform", "usage"], OperationClass::NewIntent).await?;
            tx.event_destinations.clone_from(&self.event_destinations);
        }
        Ok((tx, replay))
    }
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(stored: &str) -> Result<T, ProblemCode> {
    billium_core::scan_json_strict(stored.as_bytes())
        .and_then(|document| document.decode().map_err(Into::into))
        .map_err(|_| ProblemCode::LookupUnavailable)
}

mod overage;
pub(super) use overage::validate_token_overage;
