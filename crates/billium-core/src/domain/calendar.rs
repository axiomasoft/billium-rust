use std::{fmt, str::FromStr};

use super::MoneyError;
use jiff::{Timestamp, civil::Date};
use serde::{Deserialize, Serialize};

/// Gregorian business date on the four-digit-year wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BusinessDate(Date);

impl BusinessDate {
    /// Constructs a calendar date, checking the year, month and day.
    pub fn new(year: i16, month: i8, day: i8) -> Result<Self, MoneyError> {
        if !(0..=9999).contains(&year) {
            return Err(MoneyError::InvalidDate(year.to_string()));
        }
        Date::new(year, month, day).map(Self).map_err(bad_date)
    }

    /// Parses YYYY-MM-DD, including leap-year validation.
    pub fn parse(raw: &str) -> Result<Self, MoneyError> {
        if !matches_shape(raw.as_bytes(), b"dddd-dd-dd") {
            return Err(MoneyError::InvalidDate(raw.to_owned()));
        }
        raw.parse::<Date>().map(Self).map_err(bad_date)
    }

    /// Underlying calendar value for date arithmetic.
    pub const fn inner(self) -> Date {
        self.0
    }
}

fn matches_shape(bytes: &[u8], shape: &[u8]) -> bool {
    bytes.len() == shape.len()
        && bytes.iter().zip(shape).all(|(&b, &s)| {
            if s == b'd' {
                b.is_ascii_digit()
            } else {
                b == s
            }
        })
}

fn bad_date(err: jiff::Error) -> MoneyError {
    MoneyError::InvalidDate(err.to_string())
}

impl fmt::Display for BusinessDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for BusinessDate {
    type Err = MoneyError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw)
    }
}

/// Inclusive business-date interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "RangeBounds")]
pub struct DateRange {
    start: BusinessDate,
    end: BusinessDate,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RangeBounds {
    start: BusinessDate,
    end: BusinessDate,
}

impl TryFrom<RangeBounds> for DateRange {
    type Error = MoneyError;

    fn try_from(bounds: RangeBounds) -> Result<Self, Self::Error> {
        Self::new(bounds.start, bounds.end)
    }
}

impl DateRange {
    /// Rejects inverted bounds.
    pub fn new(start: BusinessDate, end: BusinessDate) -> Result<Self, MoneyError> {
        if start > end {
            return Err(MoneyError::InvalidDate(format!(
                "start {start} > end {end}"
            )));
        }
        Ok(Self { start, end })
    }

    /// Inclusive first day.
    pub const fn start(self) -> BusinessDate {
        self.start
    }

    /// Inclusive last day.
    pub const fn end(self) -> BusinessDate {
        self.end
    }
}

/// UTC instant retaining the wire's fractional precision for lossless re-encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UtcTimestamp {
    instant: Timestamp,
    precision: u8,
}

impl UtcTimestamp {
    /// Parses the Billium UTC Z profile with up to six fractional digits.
    pub fn parse(raw: &str) -> Result<Self, MoneyError> {
        let invalid = || MoneyError::InvalidDate(raw.to_owned());
        let Some(body) = raw.strip_suffix('Z') else {
            return Err(invalid());
        };
        let (seconds, fraction) = body
            .split_once('.')
            .map_or((body, None), |(s, f)| (s, Some(f)));
        if !matches_shape(seconds.as_bytes(), b"dddd-dd-ddTdd:dd:dd") || seconds.ends_with(":60") {
            return Err(invalid());
        }
        let precision = match fraction {
            None => 0,
            Some(digits)
                if (1..=6).contains(&digits.len())
                    && digits.bytes().all(|b| b.is_ascii_digit()) =>
            {
                u8::try_from(digits.len()).map_err(|_| invalid())?
            }
            _ => return Err(invalid()),
        };
        Ok(Self {
            instant: raw.parse().map_err(bad_date)?,
            precision,
        })
    }

    /// Returns the instant for chronological comparisons and arithmetic.
    pub const fn inner(self) -> Timestamp {
        self.instant
    }
}

impl fmt::Display for UtcTimestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.*}", usize::from(self.precision), self.instant)
    }
}

impl FromStr for UtcTimestamp {
    type Err = MoneyError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw)
    }
}
