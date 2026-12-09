use std::{fmt, str::FromStr};

use thiserror::Error;

/// Failure validating a billing primitive or computing an exact amount.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum MoneyError {
    /// Code absent from the pinned ISO 4217 catalog.
    #[error("unknown billing currency `{0}`")]
    InvalidCurrency(String),
    /// Combining amounts in different currencies would discard their units.
    #[error("currency mismatch: {0} and {1}")]
    CurrencyMismatch(CurrencyCode, CurrencyCode),
    /// Result exceeds the integer representation.
    #[error("monetary arithmetic overflow")]
    Overflow,
    /// Exact division requires a strictly positive denominator.
    #[error("nonpositive denominator {0}")]
    NonPositiveDenominator(i128),
    /// Invalid calendar value, interval or UTC wire timestamp.
    #[error("invalid date or time: {0}")]
    InvalidDate(String),
}

/// ISO 4217 currency in Billium's revision catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CurrencyCode {
    code: &'static str,
    scale: u8,
}

impl CurrencyCode {
    /// Finds the code and its exact minor-unit exponent in the pinned catalog.
    pub fn parse(raw: &str) -> Result<Self, MoneyError> {
        const CURRENCIES: &[(&str, u8)] = include!(concat!(env!("OUT_DIR"), "/currencies.rs"));
        let i = CURRENCIES
            .binary_search_by_key(&raw, |&(code, _)| code)
            .map_err(|_| MoneyError::InvalidCurrency(raw.to_owned()))?;
        let (code, scale) = CURRENCIES[i];
        Ok(Self { code, scale })
    }

    /// Three uppercase ASCII letters.
    pub const fn as_str(self) -> &'static str {
        self.code
    }

    /// Number of decimal places in the legacy major-unit representation.
    pub const fn scale(self) -> u8 {
        self.scale
    }
}

impl fmt::Display for CurrencyCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code)
    }
}

impl FromStr for CurrencyCode {
    type Err = MoneyError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw)
    }
}

/// Operational money covers the entire signed 64-bit minor-unit range (BC-MW-09).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Money {
    /// Signed ISO minor units.
    pub minor: i64,
    /// Currency of these units.
    pub currency: CurrencyCode,
}

impl Money {
    /// Constructs an exact billing amount.
    pub const fn new(minor: i64, currency: CurrencyCode) -> Self {
        Self { minor, currency }
    }

    /// Returns exact minor units after checking the expected currency.
    pub fn minor_in(self, currency: CurrencyCode) -> Result<i64, MoneyError> {
        if self.currency != currency {
            return Err(MoneyError::CurrencyMismatch(self.currency, currency));
        }
        Ok(self.minor)
    }

    /// Adds two same-currency amounts, rejecting overflow (BC-MW-13).
    pub fn checked_add(self, rhs: Self) -> Result<Self, MoneyError> {
        let minor = self
            .minor
            .checked_add(rhs.minor_in(self.currency)?)
            .ok_or(MoneyError::Overflow)?;
        Ok(Self::new(minor, self.currency))
    }

    /// Subtracts two same-currency amounts, rejecting overflow.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, MoneyError> {
        let minor = self
            .minor
            .checked_sub(rhs.minor_in(self.currency)?)
            .ok_or(MoneyError::Overflow)?;
        Ok(Self::new(minor, self.currency))
    }
}
