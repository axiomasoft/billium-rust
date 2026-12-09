use std::fmt;

use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use super::jcs::{JcsError, scan_json_strict};
use crate::{CurrencyCode, Money, ProblemCode};

/// Billium major-unit MoneyWire. Serialization emits the full ISO currency
/// scale. Embedded deserialization uses the legacy fixed-scale contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoneyWire(pub Money);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AmountFields {
    amount: String,
    currency: CurrencyCode,
}

// A JSON object is mandatory. Serde's default struct visitor also accepts a
// positional array, which is outside the legacy MoneyWire contract.
struct MoneyObject;

impl<'de> Visitor<'de> for MoneyObject {
    type Value = AmountFields;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a MoneyWire object with amount and currency")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        AmountFields::deserialize(MapAccessDeserializer::new(map))
    }
}

#[derive(Clone, Copy)]
enum AmountScale {
    Fixed,
    ExactlyRepresentable,
}

impl AmountFields {
    fn into_money(self, profile: AmountScale) -> Result<MoneyWire, ProblemCode> {
        let invalid = ProblemCode::MoneyScaleInvalid;
        let scale = usize::from(self.currency.scale());
        let signed = self.amount.as_str();
        let magnitude = signed.strip_prefix('-').unwrap_or(signed);
        let (whole, fraction) = match magnitude.split_once('.') {
            Some((_, "")) => return Err(invalid),
            Some(parts) => parts,
            None => (magnitude, ""),
        };
        if whole.is_empty()
            || (whole.len() > 1 && whole.starts_with('0'))
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return Err(invalid);
        }
        if matches!(profile, AmountScale::Fixed) && fraction.len() != scale
            || fraction.bytes().skip(scale).any(|b| b != b'0')
        {
            return Err(invalid);
        }

        // Accumulate below zero so i64::MIN has its full extra unit of range.
        let mut digits = whole
            .bytes()
            .chain(fraction.bytes().chain(std::iter::repeat(b'0')).take(scale));
        let negative_minor = digits
            .try_fold(0_i64, |n, b| {
                n.checked_mul(10)?.checked_sub(i64::from(b - b'0'))
            })
            .ok_or(ProblemCode::ValidationInvalid)?;
        let minor = if signed.starts_with('-') {
            if negative_minor == 0 {
                return Err(invalid);
            }
            negative_minor
        } else {
            negative_minor
                .checked_neg()
                .ok_or(ProblemCode::ValidationInvalid)?
        };
        Ok(MoneyWire(Money::new(minor, self.currency)))
    }
}

impl MoneyWire {
    /// Decode BC-MW-03/05. The amount must have exactly the currency's scale.
    pub fn parse_legacy(raw: &[u8]) -> Result<Self, ProblemCode> {
        Self::parse(raw, AmountScale::Fixed)
    }

    /// Decode FinBridge economic content. Extra or missing fractional digits
    /// are permitted only when the value is exactly representable in minor units.
    pub fn parse_finbridge(raw: &[u8]) -> Result<Self, ProblemCode> {
        Self::parse(raw, AmountScale::ExactlyRepresentable)
    }

    /// Decode an embedded FinBridge amount without changing its transport spelling.
    pub fn deserialize_finbridge<'de, D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        input
            .deserialize_map(MoneyObject)?
            .into_money(AmountScale::ExactlyRepresentable)
            .map_err(de::Error::custom)
    }

    fn parse(raw: &[u8], profile: AmountScale) -> Result<Self, ProblemCode> {
        let json = scan_json_strict(raw).map_err(|error| match error {
            // PHP reports a numeric MoneyWire field as a scale error, but
            // malformed JSON must retain the syntax failure from Json::decode.
            JcsError::InvalidNumber if serde_json::from_slice::<de::IgnoredAny>(raw).is_ok() => {
                ProblemCode::MoneyScaleInvalid
            }
            _ => ProblemCode::ValidationInvalid,
        })?;
        let fields = Deserializer::deserialize_map(json.into_value(), MoneyObject)
            .map_err(|_| ProblemCode::MoneyScaleInvalid)?;
        fields.into_money(profile)
    }
}

impl Serialize for MoneyWire {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Money { minor, currency } = self.0;
        let scale = currency.scale();
        let amount = if scale == 0 {
            minor.to_string()
        } else {
            let divisor = 10_u64.pow(u32::from(scale));
            let magnitude = minor.unsigned_abs();
            let sign = if minor < 0 { "-" } else { "" };
            format!(
                "{sign}{}.{:0width$}",
                magnitude / divisor,
                magnitude % divisor,
                width = usize::from(scale)
            )
        };
        AmountFields { amount, currency }.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MoneyWire {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_map(MoneyObject)?
            .into_money(AmountScale::Fixed)
            .map_err(de::Error::custom)
    }
}
