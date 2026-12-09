//! Pre-deserialization checks adapted from aifina-core/src/jcs.rs (e7a9319).
use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::Deserializer;

use super::jcs::JcsError;

// RFC 7493 interoperable integer range.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// Check lexical information that would be lost by parsing into a JSON object.
/// The caller then checks the complete JSON grammar with serde_json.
pub(super) fn check_tokens(raw: &str) -> Result<(), JcsError> {
    let mut bytes = raw.as_bytes();
    let mut objects: Vec<BTreeSet<String>> = Vec::new();
    while let Some((&first, rest)) = bytes.split_first() {
        match first {
            b'{' => {
                if objects.len() >= 128 {
                    return Err(JcsError::NestingLimit);
                }
                objects.push(BTreeSet::new());
            }
            b'}' => {
                objects.pop();
            }
            b'"' => {
                // Serde decodes the key before comparison and validates surrogate pairs.
                let mut decoder = Deserializer::from_slice(bytes);
                let string = String::deserialize(&mut decoder)?;
                let end = decoder.into_iter::<String>().byte_offset();
                bytes = &bytes[end..];
                let next_token = bytes.iter().find(|b| !b.is_ascii_whitespace());
                if next_token == Some(&b':')
                    && let Some(keys) = objects.last_mut()
                    && !keys.insert(string.clone())
                {
                    return Err(JcsError::DuplicateKey(string));
                }
                continue;
            }
            b'-' | b'0'..=b'9' => {
                let end = bytes
                    .iter()
                    .position(|b| !matches!(b, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'))
                    .unwrap_or(bytes.len());
                let (literal, remaining) = bytes.split_at(end);
                let number = std::str::from_utf8(literal)?.parse::<i64>();
                if !number.is_ok_and(|n| n.unsigned_abs() <= MAX_SAFE_INTEGER) {
                    return Err(JcsError::InvalidNumber);
                }
                bytes = remaining;
                continue;
            }
            _ => {}
        }
        bytes = rest;
    }
    Ok(())
}
