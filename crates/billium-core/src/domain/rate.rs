use super::MoneyError;
use serde::{Deserialize, Serialize};

/// Exact ratio with a positive denominator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RationalRate {
    num: i64,
    den: i64,
}

impl RationalRate {
    /// Validates the denominator before any amount is applied.
    pub fn new(num: i64, den: i64) -> Result<Self, MoneyError> {
        if den <= 0 {
            return Err(MoneyError::NonPositiveDenominator(i128::from(den)));
        }
        Ok(Self { num, den })
    }
}

/// Rounding policy selected by the caller for each division.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RoundingMode {
    /// Nearest, with ties away from zero (BC-MW-18).
    HalfUp,
    /// Nearest, with ties to an even integer (BC-MW-18).
    HalfEven,
    /// Toward negative infinity.
    Floor,
    /// Toward positive infinity.
    Ceil,
    /// Donor rule for two-decimal currencies: nearest multiple of 100 minor
    /// units, with ties away from zero.
    WholeUnitHalfUp,
}

/// Divides signed integers exactly up to the specified rounding step.
pub fn div_rounded(num: i128, den: i128, mode: RoundingMode) -> Result<i128, MoneyError> {
    if den <= 0 {
        return Err(MoneyError::NonPositiveDenominator(den));
    }
    let (q, r) = (num / den, num % den);
    let bump = match mode {
        RoundingMode::HalfUp | RoundingMode::HalfEven => {
            let twice = r.unsigned_abs() * 2;
            let divisor = den.unsigned_abs();
            twice > divisor || (twice == divisor && (mode == RoundingMode::HalfUp || q % 2 != 0))
        }
        RoundingMode::Floor => r < 0,
        RoundingMode::Ceil => r > 0,
        RoundingMode::WholeUnitHalfUp => {
            // q truncates toward zero. Its last two digits already decide
            // whether the exact quotient is at least half a unit from zero.
            let units = q / 100 + if (q % 100).abs() >= 50 { q.signum() } else { 0 };
            return units.checked_mul(100).ok_or(MoneyError::Overflow);
        }
    };
    Ok(if bump { q + num.signum() } else { q })
}

/// Applies an exact rate to minor units using a widened product.
pub fn apply_rational_rate(
    minor: i64,
    rate: RationalRate,
    mode: RoundingMode,
) -> Result<i64, MoneyError> {
    let product = i128::from(minor) * i128::from(rate.num);
    i64::try_from(div_rounded(product, i128::from(rate.den), mode)?)
        .map_err(|_| MoneyError::Overflow)
}
