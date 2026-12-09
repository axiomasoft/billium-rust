//! PostgreSQL 19 storage for billing installations and seller-scoped operations.
#![forbid(unsafe_code)]

mod adapters;
mod application;
mod domain;
mod ports;

pub use adapters::{BillingSchema, PgStore, StoreError, TenantTx, migrate_platform};
pub use application::CommandLeaseEpoch;
pub use domain::TenantScope;
pub use ports::SemanticQuery;
