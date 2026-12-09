use billium_core::{Money, ProblemCode, RoundingMode, div_rounded};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, fmt, str::FromStr};

/// Nonnegative exact decimal for quantities and sub-minor pricing inputs.
/// Inputs have at most 12 decimal places. Calculated prices can have up to 24.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Decimal {
    pub(super) units: i128,
    pub(super) scale: u8,
}

impl Decimal {
    /// Whether this exact decimal is zero at any scale.
    pub const fn is_zero(self) -> bool {
        self.units == 0
    }

    pub(crate) const ZERO: Self = Self::scaled(0, 0);

    pub(super) const fn scaled(units: i128, scale: u8) -> Self {
        Self { units, scale }
    }

    pub(super) fn rescale(self, scale: u8) -> Result<i128, ProblemCode> {
        let shift = scale
            .checked_sub(self.scale)
            .ok_or(ProblemCode::ValidationInvalid)?;
        self.units
            .checked_mul(power(shift))
            .ok_or(ProblemCode::ValidationInvalid)
    }

    pub(super) fn compare(self, rhs: Self) -> Ordering {
        let (left, right) = (power(self.scale), power(rhs.scale));
        (self.units / left).cmp(&(rhs.units / right)).then_with(|| {
            let scale = self.scale.max(rhs.scale);
            let lhs_fraction = (self.units % left) * power(scale - self.scale);
            let rhs_fraction = (rhs.units % right) * power(scale - rhs.scale);
            lhs_fraction.cmp(&rhs_fraction)
        })
    }

    pub(super) fn add(self, rhs: Self) -> Result<Self, ProblemCode> {
        let scale = self.scale.max(rhs.scale);
        let units = self
            .rescale(scale)?
            .checked_add(rhs.rescale(scale)?)
            .ok_or(ProblemCode::ValidationInvalid)?;
        Ok(Self::scaled(units, scale))
    }

    pub(super) fn subtract(self, rhs: Self) -> Result<Self, ProblemCode> {
        let scale = self.scale.max(rhs.scale);
        Ok(Self::scaled(
            self.rescale(scale)? - rhs.rescale(scale)?,
            scale,
        ))
    }

    pub(super) fn multiply(self, rhs: Self) -> Result<Self, ProblemCode> {
        let units = self
            .units
            .checked_mul(rhs.units)
            .ok_or(ProblemCode::ValidationInvalid)?;
        Ok(Self::scaled(units, self.scale + rhs.scale))
    }

    /// Converts the exact subtotal to integer minor units with an explicit policy.
    pub fn to_money(
        self,
        currency: billium_core::CurrencyCode,
        mode: RoundingMode,
    ) -> Result<Money, ProblemCode> {
        let rounded = if self.scale <= currency.scale() {
            div_rounded(self.rescale(currency.scale())?, 1, mode)
        } else {
            div_rounded(self.units, power(self.scale - currency.scale()), mode)
        };
        let minor = rounded
            .ok()
            .and_then(|value| i64::try_from(value).ok())
            .ok_or(ProblemCode::ValidationInvalid)?;
        Ok(Money::new(minor, currency))
    }
}

pub(super) fn power(scale: u8) -> i128 {
    10_i128.pow(u32::from(scale))
}

impl FromStr for Decimal {
    type Err = ProblemCode;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let (integer, fraction) = match raw.split_once('.') {
            Some((_, "")) => return Err(ProblemCode::ValidationInvalid),
            Some(parts) => parts,
            None => (raw, ""),
        };
        if raw.len() > 40
            || integer.is_empty()
            || (integer.starts_with('0') && integer.len() > 1)
            || fraction.len() > 12
            || !integer
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        let units = format!("{integer}{fraction}")
            .parse()
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        Ok(Self::scaled(
            units,
            u8::try_from(fraction.len()).map_err(|_| ProblemCode::ValidationInvalid)?,
        ))
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.scale == 0 {
            return self.units.fmt(formatter);
        }
        let den = power(self.scale);
        let (whole, fraction) = (self.units / den, self.units % den);
        write!(
            formatter,
            "{whole}.{fraction:0width$}",
            width = usize::from(self.scale)
        )
    }
}

impl TryFrom<String> for Decimal {
    type Error = ProblemCode;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        raw.parse()
    }
}

impl From<Decimal> for String {
    fn from(value: Decimal) -> Self {
        value.to_string()
    }
}
