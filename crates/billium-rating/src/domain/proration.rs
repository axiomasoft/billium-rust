use billium_core::{ProblemCode, UtcTimestamp};
use jiff::{Timestamp, civil::Time, tz::TimeZone};
use serde::{Deserialize, Serialize};

use super::Decimal;

/// Half-open period for an occurrence and its source quantities.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RatingPeriod {
    /// Inclusive period start.
    pub start: UtcTimestamp,
    /// Exclusive period end.
    pub end: UtcTimestamp,
}

/// Pinned proration policy from the source occurrence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "id",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ProrationPolicy {
    /// Charge the full period.
    None,
    /// Elapsed whole UTC seconds from the period start.
    ElapsedSeconds {
        /// End of the charged part of the period.
        effective_at: UtcTimestamp,
    },
    /// Elapsed days between local midnight boundaries.
    LocalCalendarDays {
        /// End of the charged part of the period.
        effective_at: UtcTimestamp,
        /// IANA time zone pinned on the occurrence.
        timezone: String,
    },
}

/// Exact resolved ratio retained independently of future timezone data.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProrationFraction {
    elapsed: Decimal,
    total: Decimal,
}

impl ProrationFraction {
    pub(crate) fn ratio(self) -> Result<(i128, i128), ProblemCode> {
        if self.elapsed.scale != 0
            || self.total.scale != 0
            || self.total.units <= 0
            || self.elapsed.units > self.total.units
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok((self.elapsed.units, self.total.units))
    }
}

impl ProrationPolicy {
    /// Resolve the policy at booking time and preserve the original numerator and denominator.
    pub fn resolve(&self, period: RatingPeriod) -> Result<ProrationFraction, ProblemCode> {
        let start = period.start.inner();
        let end = period.end.inner();
        if start >= end {
            return Err(ProblemCode::ValidationInvalid);
        }
        let effective = match self {
            Self::None => return Ok(fraction(1, 1)),
            Self::ElapsedSeconds { effective_at }
            | Self::LocalCalendarDays { effective_at, .. } => effective_at.inner(),
        };
        if !(start..=end).contains(&effective) {
            return Err(ProblemCode::ValidationInvalid);
        }
        match self {
            Self::None => Ok(fraction(1, 1)),
            Self::ElapsedSeconds { .. } => {
                if [start, effective, end]
                    .iter()
                    .any(|time| time.subsec_nanosecond() != 0)
                {
                    return Err(ProblemCode::ValidationInvalid);
                }
                Ok(fraction(
                    effective.as_second() - start.as_second(),
                    end.as_second() - start.as_second(),
                ))
            }
            Self::LocalCalendarDays { timezone, .. } => {
                let zone = TimeZone::get(timezone).map_err(|_| ProblemCode::ValidationInvalid)?;
                let date = |instant: Timestamp| {
                    let local = instant.to_zoned(zone.clone());
                    if local.time() != Time::midnight() {
                        return Err(ProblemCode::ValidationInvalid);
                    }
                    Ok(local.date())
                };
                let start = date(start)?;
                let elapsed = start.duration_until(date(effective)?).as_secs() / 86_400;
                let total = start.duration_until(date(end)?).as_secs() / 86_400;
                if total <= 0 || !(0..=total).contains(&elapsed) {
                    return Err(ProblemCode::ValidationInvalid);
                }
                Ok(fraction(elapsed, total))
            }
        }
    }
}

fn fraction(elapsed: i64, total: i64) -> ProrationFraction {
    ProrationFraction {
        elapsed: Decimal::scaled(i128::from(elapsed), 0),
        total: Decimal::scaled(i128::from(total), 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::tax::subtotal;
    use billium_core::{CurrencyCode, RoundingMode};
    use std::error::Error;

    #[test]
    fn elapsed_proration_preserves_fraction_until_rounding() -> Result<(), Box<dyn Error>> {
        // PHP a3910f4 ProrationCalculatorTest::test_periods_use_exact_seconds_or_local_days.
        let period = RatingPeriod {
            start: "2027-01-01T00:00:00Z".parse()?,
            end: "2027-02-01T00:00:00Z".parse()?,
        };
        let fraction = ProrationPolicy::ElapsedSeconds {
            effective_at: "2027-01-16T00:00:00Z".parse()?,
        }
        .resolve(period)?;
        let amount = subtotal(
            "31.00".parse()?,
            fraction.ratio()?,
            CurrencyCode::parse("USD")?,
            RoundingMode::HalfUp,
        )?;
        assert_eq!(amount.minor, 1500);
        Ok(())
    }

    #[test]
    fn leap_day_and_dst_prorate_using_the_pinned_clock() -> Result<(), Box<dyn Error>> {
        for (start, effective, end, days, hours) in [
            (
                "2024-02-01T05:00:00Z",
                "2024-02-29T05:00:00Z",
                "2024-03-01T05:00:00Z",
                (28, 29),
                (672, 696),
            ),
            (
                "2024-03-09T05:00:00Z",
                "2024-03-11T04:00:00Z",
                "2024-03-12T04:00:00Z",
                (2, 3),
                (47, 71),
            ),
            (
                "2024-11-02T04:00:00Z",
                "2024-11-04T05:00:00Z",
                "2024-11-05T05:00:00Z",
                (2, 3),
                (49, 73),
            ),
        ] {
            let period = RatingPeriod {
                start: start.parse()?,
                end: end.parse()?,
            };
            let effective_at = effective.parse()?;
            let local = ProrationPolicy::LocalCalendarDays {
                effective_at,
                timezone: "America/New_York".into(),
            };
            assert_eq!(local.resolve(period)?.ratio()?, days);
            let elapsed = ProrationPolicy::ElapsedSeconds { effective_at };
            assert_eq!(
                elapsed.resolve(period)?.ratio()?,
                (hours.0 * 3600, hours.1 * 3600)
            );
        }
        Ok(())
    }
}
