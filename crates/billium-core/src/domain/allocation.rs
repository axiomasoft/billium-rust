use super::{CurrencyCode, Money, MoneyError, RoundingMode, div_rounded};
use std::cmp::Reverse;
use thiserror::Error;

/// Errors for positional Hamilton allocation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AllocationError {
    /// An allocation needs at least one recipient.
    #[error("allocation weights must be nonempty")]
    EmptyBuckets,
    /// Weights must be nonnegative even for refunds.
    #[error("negative allocation weight")]
    NegativeWeight,
    /// A positive weight is required even if the total is zero.
    #[error("sum of weights must be positive")]
    ZeroTotalWeight,
    /// The rounded target cannot be reached by floor and ceiling quotas.
    #[error("rounded target exceeds the allocation quota bounds")]
    UnreachableTarget,
    /// A share cannot be represented in signed minor units.
    #[error(transparent)]
    Money(#[from] MoneyError),
}

/// Hamilton largest-remainder allocation (BC-MW-14 through BC-MW-16).
pub struct MoneyAllocation;

impl MoneyAllocation {
    /// Splits the magnitude using floor quotas, awards residual units by
    /// descending remainder then ascending input index, and restores the sign.
    pub fn allocate_indexed(total: Money, weights: &[i64]) -> Result<Vec<Money>, AllocationError> {
        if weights.is_empty() {
            return Err(AllocationError::EmptyBuckets);
        }
        if weights.iter().any(|&weight| weight < 0) {
            return Err(AllocationError::NegativeWeight);
        }
        let denominator: i128 = weights.iter().copied().map(i128::from).sum();
        if denominator == 0 {
            return Err(AllocationError::ZeroTotalWeight);
        }

        let magnitude = i128::from(total.minor).abs();
        Self::allocate(
            total,
            weights.iter().map(|&weight| magnitude * i128::from(weight)),
            denominator,
        )
    }

    /// Rounds the group sum of exact nonnegative minor-unit quotas and
    /// distributes residual units by the original fractional remainders.
    pub fn allocate_quotas(
        currency: CurrencyCode,
        numerators: &[i128],
        denominator: i128,
        rounding: RoundingMode,
    ) -> Result<Vec<Money>, AllocationError> {
        if numerators.is_empty() {
            return Err(AllocationError::EmptyBuckets);
        }
        let sum = numerators.iter().try_fold(0_i128, |sum, &numerator| {
            if numerator < 0 {
                return Err(AllocationError::NegativeWeight);
            }
            sum.checked_add(numerator)
                .ok_or(AllocationError::Money(MoneyError::Overflow))
        })?;
        let minor = i64::try_from(div_rounded(sum, denominator, rounding)?)
            .map_err(|_| MoneyError::Overflow)?;
        Self::allocate(
            Money::new(minor, currency),
            numerators.iter().copied(),
            denominator,
        )
    }

    fn allocate(
        total: Money,
        numerators: impl ExactSizeIterator<Item = i128>,
        denominator: i128,
    ) -> Result<Vec<Money>, AllocationError> {
        let mut leftover = i128::from(total.minor).abs();
        let mut shares = Vec::with_capacity(numerators.len());
        let mut remainders = Vec::with_capacity(numerators.len());
        for (index, numerator) in numerators.enumerate() {
            let quota = numerator / denominator;
            shares.push(quota);
            let remainder = numerator % denominator;
            if remainder != 0 {
                remainders.push((Reverse(remainder), index));
            }
            leftover -= quota;
        }
        let count = usize::try_from(leftover).map_err(|_| AllocationError::UnreachableTarget)?;
        if count > remainders.len() {
            return Err(AllocationError::UnreachableTarget);
        }
        if count != 0 {
            remainders.sort_unstable();
            for &(_, index) in remainders.iter().take(count) {
                shares[index] += 1;
            }
        }
        shares
            .into_iter()
            .map(|share| {
                let signed = if total.minor < 0 { -share } else { share };
                let minor = i64::try_from(signed).map_err(|_| MoneyError::Overflow)?;
                Ok(Money::new(minor, total.currency))
            })
            .collect()
    }
}
