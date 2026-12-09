mod collection;
pub use collection::{PgCollection, PgDunning};
mod execution;
pub use execution::{ExecutionContext, PgExecution, PgFiscal, ReadReservation};
mod documents;
pub use documents::{ConfiguredRender, PgDocumentRendering, PgDocuments, RenderCoordinates};
mod observations;
pub use observations::*;
mod receivables;
pub use receivables::{LegacyReallocation, ReadReallocationReceipt, ReceivableHandler};
mod accounting;
mod authority;
mod control_receipt;
mod module_lifecycle;

pub use authority::*;
pub use module_lifecycle::*;

mod feed;

pub use feed::PgFeed;
mod financial_runner;
mod inbox;
mod migration;
mod operations;
pub use operations::{
    BalanceDelta, CheckServerAdmission, OperationalMetrics, ReadOperationalMetrics,
};
mod publication;
mod query;
mod receipt;
mod relay;
mod retention;
mod tenant_tx;

pub use relay::{PgRelay, RelayReport};
pub use retention::{OutboxWatermark, PruneEvents, ReadOutboxWatermark};

pub use financial_runner::PgFinancialRunner;
pub use inbox::{InboxQuery, ObservationContext, PgInbox};
pub use migration::migrate_platform;
pub use receipt::BackfillReceiptLookup;
pub use tenant_tx::{PgStore, TenantTx};

use thiserror::Error;

/// Validated PostgreSQL namespace used by migrations and runtime queries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BillingSchema(String);

impl BillingSchema {
    /// Accepts the BilliumSchema identifier grammar and excludes system namespaces.
    pub fn new(name: &str) -> Result<Self, StoreError> {
        let first = name.as_bytes().first();
        if first.is_none_or(|b| !b.is_ascii_lowercase() && *b != b'_')
            || name.len() > 63
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            || name.starts_with("pg_")
            || name == "information_schema"
        {
            return Err(StoreError::InvalidSchema);
        }
        Ok(Self(name.to_owned()))
    }
}

/// Storage configuration and transaction failures.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Unsupported schema name.
    #[error("invalid billing schema identifier")]
    InvalidSchema,
    /// PostgreSQL major version differs from the supported data plane.
    #[error("billing storage requires PostgreSQL 19")]
    UnsupportedVersion,
    /// The runtime connection must operate with row security enforced.
    #[error("billing transactions require the restricted billium_app role")]
    RuntimeRole,
    /// The runtime needs USAGE on a schema managed by a separate owner.
    #[error("billium_app needs USAGE without CREATE on the configured billing schema")]
    SchemaPrivileges,
    /// A PostgreSQL operation failed.
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    /// The versioned platform migration could not be applied or validated.
    #[error(transparent)]
    Migration(#[from] sqlx_core::migrate::MigrateError),
}

#[cfg(test)]
mod tests {
    use super::BillingSchema;

    #[test]
    fn validates_postgres_schema_identifiers() {
        assert!(BillingSchema::new("billing_test").is_ok());
        assert!(BillingSchema::new(&"a".repeat(63)).is_ok());
        for name in [
            "",
            "pg_temp",
            "information_schema",
            "1billing",
            "bill.ing",
            "a\"b",
            &"a".repeat(64),
        ] {
            assert!(BillingSchema::new(name).is_err());
        }
    }
}

mod usage;
pub use usage::{PgUsage, UsageContext};

mod pricing;
mod rating;
pub use pricing::PgPricing;

mod schedule;
pub use schedule::PgSchedule;

mod history;
pub use history::PgHistory;
