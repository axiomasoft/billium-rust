//! Durable receipts and participants in the financial command runner.
#![forbid(unsafe_code)]

mod adapters;
mod application;
mod domain;
mod ports;

pub use application::{plan_feed_sources, run_admitted};
pub use domain::{
    AppliedCommand, BusinessRefusal, CommandReceipt, CustodyDisposition, CustodyResult, Delivery,
    DeliveryCommand, DeliveryLane, DeliveryResult, FinancialCommand, InboxCommand, InboxEffect,
    JsonObject, Observation, ObservationGrant, ObservationOrigin, OutboxCommand, OutboxEvent,
    ReceiptResult, valid_reference,
};
pub use ports::{
    CustodyHandler, EventPublisher, FinancialOperation, FinancialTransaction, OpaqueReceipt,
};

pub use adapters::{
    commercial_capabilities, feed_selection_digest, issue_feed_cursor, verify_feed_cursor,
};
pub use domain::{
    EVENT_CONTRACT_REVISION, EVENT_ENVELOPE_SCHEMA, FeedBootstrap, FeedContract, FeedCursor,
    FeedEvent, FeedFilter, FeedPage, FeedPosition, FeedRef, FeedScope, FeedSelection,
};
pub use ports::{AcknowledgeBootstrap, BootstrapFeed, FeedSnapshotSource, OpenFeed, ReadFeed};

pub use domain::{
    BlockerCode, InstallationConfig, ModuleFinding, ModuleManifest, ModulePreview, ModuleState,
    OperationClass, SchemaCheckpoint, TransitionFacts,
};

pub use domain::{ExecutionRoute, IntentBinding};

pub use ports::{ModuleStatus, ModuleTransitionEvidence};
