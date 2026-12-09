use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::strict_json::check_tokens;

/// Errors on the Billium integer-only RFC 8785 wire.
#[derive(Debug, Error)]
pub enum JcsError {
    /// Invalid JSON syntax, string encoding, or canonical serialization.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// Invalid UTF-8 input bytes.
    #[error(transparent)]
    Utf8(#[from] std::str::Utf8Error),
    /// Duplicate member in a single object after JSON escape decoding.
    #[error("duplicate JSON member: {0}")]
    DuplicateKey(String),
    /// Numeric tokens must be integral and within the I-JSON safe range.
    #[error("expected an I-JSON safe integer")]
    InvalidNumber,
    /// Object nesting exceeds the JSON parser limit.
    #[error("JSON nesting limit exceeded")]
    NestingLimit,
}

/// A checked JSON body, retaining all original members until digest projection.
#[derive(Debug)]
pub struct StrictJson(Value);

/// Validates the original bytes before any member can be dropped, normalized,
/// or converted to a typed DTO. This is the ingress for signing and digests.
pub fn scan_json_strict(raw: &[u8]) -> Result<StrictJson, JcsError> {
    check_tokens(std::str::from_utf8(raw)?)?;
    Ok(StrictJson(serde_json::from_slice(raw)?))
}

impl StrictJson {
    pub(super) fn into_value(self) -> Value {
        self.0
    }

    /// RFC 8785 UTF-8 bytes of the complete body, including any digest field.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, JcsError> {
        Ok(serde_json_canonicalizer::to_vec(&self.0)?)
    }

    /// BC-ID-12/13. Omit only the selected root member (usually `digest` or
    /// `contentDigest`) and hash the remaining canonical transport bytes.
    pub fn envelope_digest(&self, member: &str) -> Result<String, JcsError> {
        let bytes = match self.0.as_object() {
            Some(fields) if fields.contains_key(member) => {
                let subject: std::collections::BTreeMap<_, _> = fields
                    .iter()
                    .filter(|(key, _)| key.as_str() != member)
                    .collect();
                serde_json_canonicalizer::to_vec(&subject)?
            }
            _ => self.canonical_bytes()?,
        };
        Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
    }

    /// Decode a typed contract after strict validation of the whole body.
    pub fn decode<T: DeserializeOwned>(self) -> Result<T, serde_json::Error> {
        serde_json::from_value(self.0)
    }
}
