//! Signed ledger-only Billium HTTP profile.
#![forbid(unsafe_code)]
mod adapters;
mod application;

/// Production entry point shared by the standalone server and embedded hosts.
pub use adapters::{AccountingSubscriber, accounting_router, history_router};
pub use adapters::{
    HostOperations, HostSpi, HttpProfile, LEGACY_OPENAPI, LegacyBindings, LegacyRequest,
    LegacyResponse, ledger_bindings, module_lifecycle_routes, router, router_with_documents,
    router_with_fiscal, router_with_host_operations, router_with_host_spi, router_with_legacy,
    router_with_remote_operations,
};
/// OpenAPI for the explicitly provisioned host operations.
pub const HOST_OPERATIONS_OPENAPI: &str =
    include_str!("../../../contracts/openapi/host-operations.json");

use billium_store_pg::{ObservationContext, PgStore};
use billium_wire::{Ed25519Signer, Ed25519Verifier};

/// One trusted host principal bound to its seller, financial session and source partition.
/// Provision independent ingress and response keys outside the HTTP request.
pub struct LedgerHost {
    /// Restricted application pool.
    pub store: PgStore,
    /// Host-admitted financial session and observation stream.
    pub context: ObservationContext,
    /// Verification keys for this principal only.
    pub verifier: Ed25519Verifier,
    /// Response signer for this installation.
    pub signer: Ed25519Signer,
}
