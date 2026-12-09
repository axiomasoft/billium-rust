mod settlement;
pub use settlement::*;
mod payment_revision;
pub use payment_revision::{PaymentDecision, PaymentRevision};
mod observation;
pub use observation::PaymentObservation;
pub(crate) use observation::REFERENCE_ESCAPE;
mod corrections;
pub use corrections::*;

use billium_core::{Money, MoneyError, ProblemCode, UtcTimestamp, decimal_i64};
use billium_platform::JsonObject;
use serde::{Deserialize, Serialize};

/// Host policy evidence captured with the obligation, including optional collection dates.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DuePolicy {
    /// Version of this due policy.
    pub due_policy_version: String,
    /// Host policy identity.
    pub source_policy_ref: String,
    /// Digest of the source policy snapshot.
    pub source_policy_snapshot_digest: String,
    /// Absent when the debt is not automatically due.
    pub due_at: Option<UtcTimestamp>,
    /// Optional later start of collection eligibility.
    pub collection_eligible_at: Option<UtcTimestamp>,
}

/// One obligation in caller-specified invoice order.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvoiceLineInput {
    /// Legacy business identity of the obligation.
    pub obligation_ref: String,
    /// Tax already included in the obligation, in its currency's minor units.
    #[serde(default, with = "decimal_i64")]
    pub tax_minor: i64,
    /// Optional frozen line details from the issuer.
    pub snapshot: Option<JsonObject>,
}

/// Exact totals of verified, same-currency invoice lines.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvoiceTotals {
    total: Money,
    tax: Money,
}

impl InvoiceTotals {
    /// Calculate from authoritative locked obligations and the supplied inclusive line taxes.
    pub fn from_lines(lines: impl IntoIterator<Item = (Money, i64)>) -> Result<Self, ProblemCode> {
        let mut lines = lines.into_iter();
        let first = lines.next().ok_or(ProblemCode::ValidationInvalid)?;
        let zero = Money::new(0, first.0.currency);
        std::iter::once(first).chain(lines).try_fold(
            Self {
                total: zero,
                tax: zero,
            },
            |sum, (amount, tax)| {
                let total = sum.total.checked_add(amount).map_err(|error| match error {
                    MoneyError::CurrencyMismatch(..) => ProblemCode::MoneyCurrencyMismatch,
                    _ => ProblemCode::ValidationInvalid,
                })?;
                if !(0..=amount.minor).contains(&tax) {
                    return Err(ProblemCode::ValidationInvalid);
                }
                // Every tax is nonnegative and bounded by its line's checked total.
                Ok(Self {
                    total,
                    tax: Money::new(sum.tax.minor + tax, total.currency),
                })
            },
        )
    }

    /// Gross invoice amount.
    pub fn total(self) -> Money {
        self.total
    }
    /// Included tax.
    pub fn tax(self) -> Money {
        self.tax
    }
    /// Net invoice amount.
    pub fn subtotal(self) -> Money {
        Money::new(self.total.minor - self.tax.minor, self.total.currency)
    }
}

/// Check the lowercase SHA-256 reference used on ledger evidence.
pub fn valid_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use billium_core::CurrencyCode;
    #[test]
    fn sums_locked_lines_and_rejects_unrepresentable_invoices() {
        let rub = CurrencyCode::parse("RUB").expect("RUB");
        let usd = CurrencyCode::parse("USD").expect("USD");
        let line = |minor| Money::new(minor, rub);
        let totals =
            InvoiceTotals::from_lines([(line(700), 100), (line(300), 0)]).expect("invoice");
        assert_eq!(
            (totals.total(), totals.subtotal(), totals.tax()),
            (line(1000), line(900), line(100))
        );
        assert_eq!(
            InvoiceTotals::from_lines([(line(1), 0), (Money::new(1, usd), 0)]),
            Err(ProblemCode::MoneyCurrencyMismatch)
        );
        for lines in [
            vec![],
            vec![(line(2), 3)],
            vec![(line(i64::MAX), 0), (line(1), 0)],
        ] {
            assert_eq!(
                InvoiceTotals::from_lines(lines),
                Err(ProblemCode::ValidationInvalid)
            );
        }
    }
}
