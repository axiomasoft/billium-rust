//! Exact billing primitives. Call [`MoneyAllocation::allocate_indexed`] with
//! a currency-tagged total and the original ordered list of weights.
#![forbid(unsafe_code)]

mod adapters;
mod domain;

pub use adapters::{DecimalId, WireMoney, decimal_i64};
pub use domain::{
    AllocationError, BusinessDate, CurrencyCode, DateRange, Money, MoneyAllocation, MoneyError,
    MonotonicUlidGenerator, PrefixedUlid, RationalRate, RoundingMode, UlidError, UtcTimestamp,
    apply_rational_rate, div_rounded,
};
