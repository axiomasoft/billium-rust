//! Transport-independent CQRS and signing ports for Billium applications.
#![forbid(unsafe_code)]

mod ports;

pub use ports::cqrs::{CommandBus, PortFuture, SemanticQuery};
pub use ports::signature::{SignatureError, WireSigner, WireVerifier};
