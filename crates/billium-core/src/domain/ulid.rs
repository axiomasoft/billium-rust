use std::{fmt, str::FromStr};
use thiserror::Error;

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Errors parsing or generating a prefixed identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum UlidError {
    /// Prefix must be three or four lowercase ASCII letters.
    #[error("invalid ULID prefix")]
    InvalidPrefix,
    /// The identifier belongs to another kind of object.
    #[error("unexpected ULID prefix")]
    PrefixMismatch,
    /// Invalid alphabet, length or high bits in the 128-bit body.
    #[error("invalid Crockford ULID body")]
    InvalidUlidBody,
    /// Milliseconds do not fit the ULID timestamp field.
    #[error("timestamp exceeds 48 bits")]
    TimestampOverflow,
    /// All 128 bits of the previous ID are set.
    #[error("monotonic ULID sequence exhausted")]
    Exhausted,
}

fn validate_prefix(prefix: &str) -> Result<(), UlidError> {
    if (3..=4).contains(&prefix.len()) && prefix.bytes().all(|b| b.is_ascii_lowercase()) {
        Ok(())
    } else {
        Err(UlidError::InvalidPrefix)
    }
}

/// Canonical prefixed ULID ordered by its COLLATE "C" text representation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PrefixedUlid(String);

impl PrefixedUlid {
    /// Validates an existing identifier without changing its spelling.
    pub fn parse(raw: &str) -> Result<Self, UlidError> {
        let (prefix, body) = raw.split_once('_').ok_or(UlidError::InvalidPrefix)?;
        validate_prefix(prefix)?;
        if body.len() != 26
            || body.as_bytes()[0] > b'7'
            || !body.bytes().all(|b| CROCKFORD.contains(&b))
        {
            return Err(UlidError::InvalidUlidBody);
        }
        Ok(Self(raw.to_owned()))
    }

    /// Validates both the identifier and its expected domain prefix.
    pub fn parse_with_prefix(expected: &str, raw: &str) -> Result<Self, UlidError> {
        let id = Self::parse(raw)?;
        if id.prefix() != expected {
            return Err(UlidError::PrefixMismatch);
        }
        Ok(id)
    }

    /// Encodes an explicit millisecond timestamp and 80 bits of entropy.
    pub fn from_parts(
        prefix: &str,
        timestamp_ms: u64,
        rand_hi: u16,
        rand_lo: u64,
    ) -> Result<Self, UlidError> {
        validate_prefix(prefix)?;
        Ok(Self::encode(prefix, bits(timestamp_ms, rand_hi, rand_lo)?))
    }

    fn encode(prefix: &str, value: u128) -> Self {
        let mut raw = String::with_capacity(prefix.len() + 27);
        raw.push_str(prefix);
        raw.push('_');
        for group in (0..26).rev() {
            let digit = ((value >> (group * 5)) & 31) as usize;
            raw.push(char::from(CROCKFORD[digit]));
        }
        Self(raw)
    }

    /// Billing object prefix.
    pub fn prefix(&self) -> &str {
        self.0.split_once('_').map_or("", |(prefix, _)| prefix)
    }

    /// Full text identifier.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn bits(timestamp_ms: u64, rand_hi: u16, rand_lo: u64) -> Result<u128, UlidError> {
    if timestamp_ms >= 1 << 48 {
        return Err(UlidError::TimestampOverflow);
    }
    Ok((u128::from(timestamp_ms) << 80) | (u128::from(rand_hi) << 64) | u128::from(rand_lo))
}

/// Caller-owned monotonic generator. Supply the clock and fresh entropy from
/// the host. Share one generator per writer to order IDs within each prefix.
#[derive(Debug, Default)]
pub struct MonotonicUlidGenerator {
    last: Option<u128>,
}

impl MonotonicUlidGenerator {
    /// Increments the previous value on repeated or regressing milliseconds.
    pub fn generate(
        &mut self,
        prefix: &str,
        timestamp_ms: u64,
        rand_hi: u16,
        rand_lo: u64,
    ) -> Result<PrefixedUlid, UlidError> {
        validate_prefix(prefix)?;
        let candidate = bits(timestamp_ms, rand_hi, rand_lo)?;
        let value = match self.last {
            Some(last) if (candidate >> 80) <= (last >> 80) => {
                last.checked_add(1).ok_or(UlidError::Exhausted)?
            }
            _ => candidate,
        };
        self.last = Some(value);
        Ok(PrefixedUlid::encode(prefix, value))
    }
}

impl fmt::Display for PrefixedUlid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PrefixedUlid {
    type Err = UlidError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw)
    }
}
