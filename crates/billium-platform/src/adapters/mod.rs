mod capabilities;
mod delivery_wire;

pub use capabilities::commercial_capabilities;
mod feed_wire;

pub use feed_wire::{feed_selection_digest, issue_feed_cursor, verify_feed_cursor};

use crate::JsonObject;
use billium_core::{ProblemCode, scan_json_strict};
use serde::{Serialize, de::DeserializeOwned};

impl JsonObject {
    /// Convert a typed object through the shared strict JSON codec.
    pub fn encode(value: &impl Serialize) -> Result<Self, ProblemCode> {
        Self::parse(&serde_json::to_vec(value).map_err(|_| ProblemCode::ValidationInvalid)?)
    }

    /// Preserve empty objects, lists and numeric member names in receipts and events.
    pub fn parse(bytes: &[u8]) -> Result<Self, ProblemCode> {
        scan_json_strict(bytes)
            .map_err(|_| ProblemCode::ValidationInvalid)?
            .decode()
            .map_err(|_| ProblemCode::ValidationInvalid)
    }

    /// Decode the validated object for a typed operation handler.
    pub fn decode<T: DeserializeOwned>(&self) -> Result<T, ProblemCode> {
        serde_json::from_value(serde_json::Value::Object(self.0.clone()))
            .map_err(|_| ProblemCode::ValidationInvalid)
    }

    /// The canonical wire representation.
    pub fn canonical(&self) -> Result<String, ProblemCode> {
        canonical(self)
    }
}

pub(crate) fn canonical(value: &impl Serialize) -> Result<String, ProblemCode> {
    let json = serde_json::to_vec(value).map_err(|_| ProblemCode::ValidationInvalid)?;
    let bytes = scan_json_strict(&json)
        .and_then(|document| document.canonical_bytes())
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    String::from_utf8(bytes).map_err(|_| ProblemCode::ValidationInvalid)
}

impl crate::ReceiptResult {
    /// Encodes the immutable result (including its legacy class/body or problem/detail).
    pub fn canonical(&self) -> Result<String, ProblemCode> {
        canonical(self)
    }

    /// Recover the original result from a stored document.
    pub fn from_stored(bytes: &[u8]) -> Result<Self, ProblemCode> {
        scan_json_strict(bytes)
            .map_err(|_| ProblemCode::LookupUnavailable)?
            .decode()
            .map_err(|_| ProblemCode::LookupUnavailable)
    }
}

impl From<crate::BusinessRefusal> for billium_core::ProblemDetails {
    fn from(refusal: crate::BusinessRefusal) -> Self {
        let mut details = Self::from(refusal.problem);
        if !refusal.detail.is_empty() {
            details.detail = Some(refusal.detail);
        }
        details
    }
}
