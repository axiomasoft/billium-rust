//! PostgreSQL 19 storage for billing installations and seller-scoped operations.
#![forbid(unsafe_code)]

mod adapters;
mod application;
mod domain;
mod ports;

pub use adapters::{
    BackfillReceiptLookup, BillingSchema, InboxQuery, ObservationContext, ObservationProof,
    OutboxWatermark, PaymentObservationContext, PgFeed, PgFinancialRunner, PgInbox,
    PgPaymentObservations, PgRelay, PgStore, PruneEvents, ReadOutboxWatermark, ReceivableHandler,
    RefundReconciler, RelayReport, StoreError, TenantTx, migrate_platform,
};
pub use adapters::{
    BalanceDelta, CheckServerAdmission, LegacyReallocation, OperationalMetrics,
    ReadOperationalMetrics, ReadReallocationReceipt,
};
pub use application::CommandLeaseEpoch;
pub use domain::{AdoptedSession, FinancialContext, TenantScope};
pub use ports::SemanticQuery;

pub use adapters::{
    CurrentRoute, LookupIntent, ModuleOperator, ModuleTransition, PgAuthorityRouter,
    PgModuleLifecycle, PreviewModule, ReadModule, RoutingChange, RoutingCommand, RoutingContext,
    SeedIntent, TransitionModule,
};

pub use adapters::{PgUsage, UsageContext};

/// Check the host's adopted session and both module barriers for observation intake.
pub struct CheckLedgerAdmission;

/// Payment status, including authenticated source evidence, at one PG snapshot.
pub struct ReadLedgerPayment(pub String);

pub use adapters::{
    ConfiguredRender, PgDocumentRendering, PgDocuments, PgPricing, PgSchedule, RenderCoordinates,
};

pub use adapters::{ExecutionContext, PgExecution, PgFiscal, ReadReservation};

pub use adapters::{PgCollection, PgDunning};

pub use adapters::PgHistory;
