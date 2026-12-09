use billium_core::{Money, ProblemCode};
use billium_platform::valid_reference;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Signed change to one obligation before invoice issue.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdjustObligation {
    /// Account owning the original obligation.
    pub billing_account_ref: String,
    /// Unique adjustment identity.
    pub adjustment_ref: String,
    /// Obligation whose original terms are retained.
    pub obligation_ref: String,
    /// Signed increase or decrease.
    pub money: Money,
    /// Source of the change in terms.
    pub cause_ref: String,
}

/// Monetary customer credit available for later allocation.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordCustomerCredit {
    /// Account owning the credit.
    pub billing_account_ref: String,
    /// Business credit identity.
    pub credit_ref: String,
    /// Economic source for deduplication.
    pub source_ref: String,
    /// Positive funds.
    pub money: Money,
}

/// Credit note treatment of existing allocations.
#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreditNoteMode {
    /// Credit at most the open balance.
    OpenOnly,
    /// Release allocations if the requested credit requires it.
    ReverseAllocations,
}

/// Amount credited against an issued invoice line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreditNoteLine {
    /// Obligation on the original invoice.
    pub obligation_ref: String,
    /// Positive gross amount.
    pub money: Money,
}

/// Append a financial credit note linked to its original invoice.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IssueCreditNote {
    /// Account owning the invoice.
    pub billing_account_ref: String,
    /// Unique business identity of the credit note.
    pub credit_note_ref: String,
    /// Issued invoice to correct.
    pub invoice_ref: String,
    /// Rule for available credit.
    pub mode: CreditNoteMode,
    /// Ordered, distinct obligations on the invoice.
    pub lines: Vec<CreditNoteLine>,
    /// Source reason for the credit.
    pub reason: String,
    /// Optional legal reference of the credit note.
    pub legal_document_ref: Option<String>,
}

impl IssueCreditNote {
    /// Validate donor line identities, currency and the 500-line bound.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        let first = self.lines.first().ok_or(ProblemCode::ValidationInvalid)?;
        if self.lines.len() > 500
            || self.credit_note_ref.contains('#')
            || ![
                &self.billing_account_ref,
                &self.credit_note_ref,
                &self.invoice_ref,
                &self.reason,
            ]
            .into_iter()
            .chain(self.legal_document_ref.iter())
            .all(|s| valid_reference(s))
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        let mut seen = BTreeSet::new();
        for line in &self.lines {
            if !valid_reference(&line.obligation_ref)
                || !seen.insert(&line.obligation_ref)
                || line.money.minor <= 0
            {
                return Err(ProblemCode::ValidationInvalid);
            }
            if line.money.currency != first.money.currency {
                return Err(ProblemCode::MoneyCurrencyMismatch);
            }
        }
        Ok(())
    }
}

/// Record write-off evidence against the issued economic document.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordWriteOff {
    /// Account owning the invoice.
    pub billing_account_ref: String,
    /// Unique correction identity.
    pub correction_ref: String,
    /// Original issued invoice.
    pub invoice_ref: String,
    /// Positive amount written off.
    pub money: Money,
    /// Source reason.
    pub reason: String,
}

/// Flag an issued or partially paid invoice as uncollectible.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MarkUncollectible {
    /// Account owning the invoice.
    pub billing_account_ref: String,
    /// Original invoice.
    pub invoice_ref: String,
    /// Reason for the transition.
    pub reason_ref: String,
    /// Operator authorization supporting this decision.
    pub authorization_ref: String,
}
