use super::PaymentObservation;

/// Cumulative facts from one revision of the same bound operation.
pub struct PaymentRevision {
    /// Source's revision counter.
    pub revision: i64,
    /// Source's operation state.
    pub state: String,
    /// Cumulative captured minor units.
    pub captured: i64,
    /// Cumulative refunded minor units.
    pub refunded: i64,
}

impl PaymentRevision {
    fn contradiction(&self, later: &Self) -> Option<&'static str> {
        if self.captured > later.captured {
            Some("regression_captured")
        } else if self.refunded > later.refunded {
            Some("regression_refunded")
        } else if matches!(
            self.state.as_str(),
            "succeeded" | "failed-terminal" | "cancelled"
        ) && self.state != later.state
        {
            Some("regression_state")
        } else {
            None
        }
    }
}

/// Disposition of a new, economically distinct operation revision.
#[derive(Debug, PartialEq, Eq)]
pub enum PaymentDecision {
    /// Assign the four totals to the charge.
    Assign,
    /// Update the refund detail without changing charge funds.
    RefundDetail,
    /// Retain the immutable history without changing the current projection.
    Stale,
    /// Preserve the last consistent funds. An existing hold persists until repair.
    Hold(Option<&'static str>),
}

impl PaymentDecision {
    /// Donor projection mode recorded in the ledger.
    pub fn mode(&self) -> &'static str {
        match self {
            Self::Assign => "assign",
            Self::RefundDetail => "refund_detail",
            Self::Stale => "stale",
            Self::Hold(_) => "hold",
        }
    }
}

impl PaymentObservation {
    /// Classify a revision after the operation is locked and same-revision replays have been resolved.
    pub fn decide(
        &self,
        applied: Option<i64>,
        held: bool,
        neighbors: &[PaymentRevision],
    ) -> PaymentDecision {
        let candidate = PaymentRevision {
            revision: self.operation_revision,
            state: self.state.clone(),
            captured: self.captured_total.0.minor,
            refunded: self.refunded_total.0.minor,
        };
        // As long as the chain is consistent, insertion only creates two new adjacent pairs.
        let reason = self.hold_reason().or_else(|| {
            neighbors.iter().find_map(|other| {
                if other.revision < candidate.revision {
                    other.contradiction(&candidate)
                } else {
                    candidate.contradiction(other)
                }
            })
        });
        if held || reason.is_some() {
            PaymentDecision::Hold(reason)
        } else if applied.is_some_and(|revision| revision > self.operation_revision) {
            PaymentDecision::Stale
        } else if self.original_payment_ref.is_some() {
            PaymentDecision::RefundDetail
        } else {
            PaymentDecision::Assign
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_states_and_cumulative_minor_units_cannot_regress() {
        let snapshot = |revision, captured, refunded, state: &str| PaymentRevision {
            revision,
            captured,
            refunded,
            state: state.into(),
        };
        let first = snapshot(1, 1000, 100, "succeeded");
        for (later, reason) in [
            (
                snapshot(2, 999, 100, "succeeded"),
                Some("regression_captured"),
            ),
            (
                snapshot(2, 1000, 99, "succeeded"),
                Some("regression_refunded"),
            ),
            (snapshot(2, 1000, 100, "pending"), Some("regression_state")),
            (snapshot(2, 3000, 100, "succeeded"), None),
        ] {
            assert_eq!(first.contradiction(&later), reason);
        }
    }
}
