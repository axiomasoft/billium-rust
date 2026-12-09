use billium_core::{Money, ProblemCode};

/// Payment status from the latest observed revision and the last consistent charge.
#[derive(Debug)]
pub struct PaymentStatus {
    /// Confirmed cumulative capture.
    pub captured: Money,
    /// Confirmed cumulative refund.
    pub refunded: Money,
    /// Net posted allocations.
    pub allocated: Money,
    /// A source discrepancy prevents spending.
    pub held: bool,
    /// An authenticated observation awaits application.
    pub pending: bool,
    /// A charge revision was admitted.
    pub applied: bool,
    /// Excess capture in the latest observed snapshot, outside confirmed cash.
    pub over_captured: Money,
    /// Excess refund in the latest observed snapshot, outside confirmed cash.
    pub over_refunded: Money,
    /// An unresolved comparison of confirmed refund basis and refund details.
    pub refund_mismatch: bool,
    /// Reason preserved with a held revision, when known.
    pub discrepancy: Option<String>,
}

impl PaymentStatus {
    /// Confirmed capacity before allocation release.
    pub fn normal_capacity(&self) -> Result<Money, ProblemCode> {
        if self.captured.currency != self.refunded.currency
            || self.captured.currency != self.allocated.currency
        {
            return Err(ProblemCode::MoneyCurrencyMismatch);
        }
        if self.refunded.minor < 0
            || self.captured.minor < self.refunded.minor
            || self.allocated.minor < 0
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(Money::new(
            self.captured.minor - self.refunded.minor,
            self.captured.currency,
        ))
    }

    /// Available for a new allocation.
    pub fn spendable(&self) -> Result<Money, ProblemCode> {
        let capacity = self.normal_capacity()?;
        Ok(Money::new(
            if self.applied && !self.held && !self.pending {
                (capacity.minor - self.allocated.minor).max(0)
            } else {
                0
            },
            capacity.currency,
        ))
    }

    /// Advisory refund decision. The release includes every placement on the payment.
    pub fn refund_authorization(
        &self,
        amount: Option<Money>,
    ) -> Result<RefundAuthorization, ProblemCode> {
        let capacity = self.normal_capacity()?;
        let requested = amount.unwrap_or(capacity);
        if requested.currency != capacity.currency {
            return Err(ProblemCode::MoneyCurrencyMismatch);
        }
        if requested.minor < 0 {
            return Err(ProblemCode::ValidationInvalid);
        }
        let after = capacity.minor - requested.minor.min(capacity.minor);
        Ok(RefundAuthorization {
            normal_capacity: capacity,
            requested,
            required_reallocation: Money::new(
                (self.allocated.minor - after).max(0),
                capacity.currency,
            ),
            allowed: self.applied
                && !self.held
                && !self.pending
                && requested.minor <= capacity.minor,
        })
    }
}

/// Advisory snapshot. Reading it never reserves or releases funds.
#[derive(Debug)]
pub struct RefundAuthorization {
    /// Captured less refunded.
    pub normal_capacity: Money,
    /// Requested refund.
    pub requested: Money,
    /// Amount that would have to be released from obligations.
    pub required_reallocation: Money,
    /// Whether the charge permits this refund.
    pub allowed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refund_release_tracks_all_placements_and_preserves_confirmed_cash_on_hold() {
        let rub = |minor| Money::new(minor, "RUB".parse().expect("currency"));
        let mut payment = PaymentStatus {
            captured: rub(10000),
            refunded: rub(0),
            allocated: rub(0),
            held: false,
            applied: true,
            pending: false,
            over_captured: rub(0),
            over_refunded: rub(0),
            discrepancy: None,
            refund_mismatch: false,
        };
        for (allocated, available, release) in [(3000, 7000, 0), (10000, 0, 5000), (3000, 7000, 0)]
        {
            payment.allocated = rub(allocated);
            assert_eq!(payment.spendable(), Ok(rub(available)));
            assert_eq!(
                payment
                    .refund_authorization(Some(rub(5000)))
                    .expect("advisory")
                    .required_reallocation,
                rub(release)
            );
        }
        payment.held = true;
        payment.over_captured = rub(1200);
        assert_eq!(payment.spendable(), Ok(rub(0)));
        let advisory = payment.refund_authorization(None).expect("held status");
        assert!(!advisory.allowed);
        assert_eq!(advisory.normal_capacity, rub(10000));
        assert_eq!(advisory.required_reallocation, rub(3000));
    }
}
