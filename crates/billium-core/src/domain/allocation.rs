use super::{Money, MoneyError};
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
        let mut leftover = magnitude;
        let mut shares = Vec::with_capacity(weights.len());
        let mut remainders = Vec::with_capacity(weights.len());
        for (index, &weight) in weights.iter().enumerate() {
            let product = magnitude * i128::from(weight);
            let quota = product / denominator;
            shares.push(quota);
            remainders.push((Reverse(product % denominator), index));
            leftover -= quota;
        }
        if leftover > 0 {
            remainders.sort_unstable();
            let count = usize::try_from(leftover).map_err(|_| MoneyError::Overflow)?;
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
