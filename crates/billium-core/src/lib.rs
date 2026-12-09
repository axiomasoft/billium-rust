//! Exact billing primitives. Call [`MoneyAllocation::allocate_indexed`] with
//! a currency-tagged total and the original ordered list of weights.
//!
//! Pass the original transport body to [`scan_json_strict`] before digest
//! verification or typed decoding. [`MoneyWire::parse_legacy`] checks the
//! producer's fixed-scale form. [`MoneyWire::parse_finbridge`] accepts exact
//! major-unit values for the consumer's economic projection.
#![forbid(unsafe_code)]

mod adapters;
mod domain;

pub use adapters::{
    DecimalId, JcsError, MoneyWire, ProblemDetails, ProblemViolation, StrictJson, WireMoney,
    decimal_i64, scan_json_strict,
};
pub use domain::{
    AllocationError, BusinessDate, CurrencyCode, DateRange, Money, MoneyAllocation, MoneyError,
    MonotonicUlidGenerator, PrefixedUlid, ProblemCode, ProblemPolicy, RationalRate, ReceiptPolicy,
    RoundingMode, UlidError, UtcTimestamp, apply_rational_rate, div_rounded,
};
