use crate::{BusinessDate, CurrencyCode, Money, PrefixedUlid, UtcTimestamp};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::{fmt, str::FromStr};

/// Canonical minor-unit wire amount. Its range and invariants coincide with
/// operational [`Money`].
pub type WireMoney = Money;

#[derive(Serialize, Deserialize)]
#[serde(remote = "Money", deny_unknown_fields)]
struct MoneyFields {
    currency: CurrencyCode,
    #[serde(with = "decimal_i64")]
    minor: i64,
}

impl Serialize for Money {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        MoneyFields::serialize(self, serializer)
    }
}

struct MoneyObject;

impl<'de> de::Visitor<'de> for MoneyObject {
    type Value = Money;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a Money object with currency and minor")
    }

    fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Money, A::Error> {
        MoneyFields::deserialize(de::value::MapAccessDeserializer::new(map))
    }
}

impl<'de> Deserialize<'de> for Money {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(MoneyObject)
    }
}

/// Serde adapter for canonical signed decimal strings spanning the full i64 range.
pub mod decimal_i64 {
    use serde::{Deserialize, Deserializer, Serializer, de};

    /// Writes a decimal string.
    pub fn serialize<S: Serializer>(value: &i64, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(value)
    }

    /// Rejects numeric JSON, negative zero, leading zeroes, signs on positive
    /// numbers and values outside the operational range.
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
        parse(&String::deserialize(d)?).map_err(de::Error::custom)
    }

    pub(super) fn parse(raw: &str) -> Result<i64, &'static str> {
        if raw == "0" {
            return Ok(0);
        }
        let digits = raw.strip_prefix('-').unwrap_or(raw);
        if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err("invalid canonical decimal integer");
        }
        raw.parse().map_err(|_| "invalid signed 64-bit integer")
    }
}

/// Positive legacy BIGINT document reference or fact cursor, encoded as a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DecimalId(i64);

impl DecimalId {
    /// Validates a stored BIGINT reference.
    pub fn new(value: i64) -> Result<Self, &'static str> {
        if value <= 0 {
            return Err("expected positive identifier");
        }
        Ok(Self(value))
    }

    /// The integer value for storage and comparison.
    pub const fn get(self) -> i64 {
        self.0
    }
}

impl fmt::Display for DecimalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for DecimalId {
    type Err = &'static str;
    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::new(decimal_i64::parse(raw)?)
    }
}

// String primitives enter through their validating parser on every JSON path.
macro_rules! string_wire {
    ($($ty:ty),+) => {$(
        impl Serialize for $ty {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(self)
            }
        }
        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                String::deserialize(d)?.parse().map_err(de::Error::custom)
            }
        }
    )+};
}

string_wire!(
    CurrencyCode,
    BusinessDate,
    UtcTimestamp,
    PrefixedUlid,
    DecimalId
);
