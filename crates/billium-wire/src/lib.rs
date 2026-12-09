//! Sign raw JSON with [`sign_json`] and verify it with [`verify_json`].
//! Pass a signer or verifier configured with the installation's trusted keys.
#![forbid(unsafe_code)]

mod adapters;
mod application;

pub use adapters::ed25519::{Ed25519Signer, Ed25519Verifier};
pub use application::signature::{WIRE_SIGNATURE_HEADER, WireError, sign_json, verify_json};
