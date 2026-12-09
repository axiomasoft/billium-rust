use billium_core::{CurrencyCode, ProblemCode, scan_json_strict};
use serde::{Deserialize, Serialize};

use super::FactType;

/// Inclusive seller watermark and currency of a reconciliation request.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadBalance {
    #[serde(with = "billium_core::decimal_i64")]
    /// Zero or the position of a committed fact in the seller stream.
    pub at_cursor_seq: i64,
    /// ISO 4217 unit of every amount in the response.
    pub currency: CurrencyCode,
}

/// Minor units in a single currency, as a fact movement or a running balance.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BalanceAmounts {
    #[serde(with = "billium_core::decimal_i64")]
    /// Outstanding receivables after allocations and corrections.
    pub open_receivables_minor: i64,
    #[serde(with = "billium_core::decimal_i64")]
    /// Net receipts that have not been allocated.
    pub unapplied_cash_minor: i64,
    #[serde(with = "billium_core::decimal_i64")]
    /// Quantified noncash exposure.
    pub open_exposures_minor: i64,
}

impl BalanceAmounts {
    /// Map an accounting fact to its three signed subledger movements.
    pub fn movement(kind: FactType, minor: i64) -> Result<Self, ProblemCode> {
        use FactType::*;
        let subtract = || minor.checked_neg().ok_or(ProblemCode::ValidationInvalid);
        let (ar, cash, exposure) = match kind {
            PaymentCaptured => (0, minor, 0),
            RefundSucceeded => (0, subtract()?, 0),
            InvoiceIssued => (minor, 0, 0),
            CreditNoteIssued | WriteOffRecorded => (subtract()?, 0, 0),
            AllocationApplied => (subtract()?, subtract()?, 0),
            AllocationReversed => (minor, minor, 0),
            ExposureOverRefund | ExposureOverCapture | ExposureDiscrepancy => (0, 0, minor),
        };
        Ok(Self::new(ar, cash, exposure))
    }

    /// Construct the three components in AR, cash, exposure order.
    pub const fn new(ar: i64, cash: i64, exposure: i64) -> Self {
        Self {
            open_receivables_minor: ar,
            unapplied_cash_minor: cash,
            open_exposures_minor: exposure,
        }
    }

    /// Apply a movement in the same currency, rejecting overflow.
    pub fn checked_add(self, movement: Self) -> Result<Self, ProblemCode> {
        let add = |a: i64, b| a.checked_add(b).ok_or(ProblemCode::ValidationInvalid);
        Ok(Self::new(
            add(self.open_receivables_minor, movement.open_receivables_minor)?,
            add(self.unapplied_cash_minor, movement.unapplied_cash_minor)?,
            add(self.open_exposures_minor, movement.open_exposures_minor)?,
        ))
    }
}

/// Closed donor envelope. Digest covers all fields except the root digest.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BalanceSnapshot {
    schema: &'static str,
    #[serde(with = "billium_core::decimal_i64")]
    at_cursor_seq: i64,
    currency: CurrencyCode,
    #[serde(flatten)]
    amounts: BalanceAmounts,
    digest: String,
}

impl ReadBalance {
    /// Seal the historical amounts with their canonical envelope digest.
    pub fn snapshot(self, amounts: BalanceAmounts) -> Result<BalanceSnapshot, ProblemCode> {
        let mut snapshot = BalanceSnapshot {
            schema: "billium.reconciliation.subledger_balance.v1",
            at_cursor_seq: self.at_cursor_seq,
            currency: self.currency,
            amounts,
            digest: String::new(),
        };
        let bytes = serde_json::to_vec(&snapshot).map_err(|_| ProblemCode::LookupUnavailable)?;
        snapshot.digest = scan_json_strict(&bytes)
            .and_then(|d| d.envelope_digest("digest"))
            .map_err(|_| ProblemCode::LookupUnavailable)?;
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // AiFina SEAM-BIL-ACC62-RECON-002, committed producer facts through 10450.
    #[test]
    fn partial_allocation_matches_subledger_oracle() -> Result<(), Box<dyn std::error::Error>> {
        let mut total = BalanceAmounts::default();
        for (kind, amount) in [
            (FactType::PaymentCaptured, 10_000_000),
            (FactType::InvoiceIssued, 14_640_000),
            (FactType::AllocationApplied, 6_100_000),
        ] {
            total = total.checked_add(BalanceAmounts::movement(kind, amount)?)?;
        }
        assert_eq!(total, BalanceAmounts::new(8_540_000, 3_900_000, 0));
        let snapshot = ReadBalance {
            at_cursor_seq: 10450,
            currency: "RUB".parse()?,
        }
        .snapshot(total)?;
        assert_eq!(
            snapshot.digest,
            "sha256:86145a94abb0f6b28147ffd26a188d155d19f5ed1795531d57392a969ce0f359"
        );
        Ok(())
    }
}
