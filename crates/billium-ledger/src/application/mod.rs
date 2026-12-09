mod corrections;
pub use corrections::*;

use std::collections::BTreeSet;

use billium_core::{Money, ProblemCode};
use billium_platform::{JsonObject, valid_reference};
use serde::{Deserialize, Serialize};

use crate::{DuePolicy, InvoiceLineInput};

/// Record one economic basis in a billing account.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordObligation {
    /// Billing account within the authenticated seller.
    pub billing_account_ref: String,
    /// Obligation business reference.
    pub obligation_ref: String,
    /// Economic identity for deduplication across command keys.
    pub basis_ref: String,
    /// Debtor identity.
    pub customer_ref: String,
    /// Charged component.
    pub component_ref: String,
    /// Original nonnegative amount due.
    pub money: Money,
    /// SHA-256 digest of the agreed terms.
    pub terms_digest: String,
    /// Price version selected by the source.
    pub price_version_ref: Option<String>,
    /// Source tax classification snapshot.
    pub tax_snapshot_ref: Option<String>,
    /// Frozen due and collection eligibility evidence.
    pub due_policy: Option<DuePolicy>,
}

fn digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}

impl RecordObligation {
    /// Validate source references, money and policy provenance before persistence.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        let refs = [
            &self.billing_account_ref,
            &self.obligation_ref,
            &self.basis_ref,
            &self.customer_ref,
            &self.component_ref,
        ];
        if self.money.minor < 0
            || !digest(&self.terms_digest)
            || !refs
                .into_iter()
                .chain(self.price_version_ref.iter())
                .chain(self.tax_snapshot_ref.iter())
                .all(|s| valid_reference(s))
            || self.due_policy.as_ref().is_some_and(|p| {
                !valid_reference(&p.due_policy_version)
                    || !valid_reference(&p.source_policy_ref)
                    || !digest(&p.source_policy_snapshot_digest)
            })
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

/// Create a draft over existing, unbilled obligations.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateInvoice {
    /// Account shared by every line.
    pub billing_account_ref: String,
    /// Invoice business reference.
    pub invoice_ref: String,
    /// Customer shared by every line.
    pub customer_ref: String,
    /// Ordered source obligations.
    pub lines: Vec<InvoiceLineInput>,
    /// Buyer and tax details supplied by the issuer.
    pub snapshot: Option<JsonObject>,
}

impl CreateInvoice {
    /// Check the donor's 500-line bound, positive references and unique membership.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        let mut seen = BTreeSet::new();
        if ![
            &self.billing_account_ref,
            &self.invoice_ref,
            &self.customer_ref,
        ]
        .into_iter()
        .all(|s| valid_reference(s))
            || !(1..=500).contains(&self.lines.len())
            || self.lines.iter().any(|l| {
                !valid_reference(&l.obligation_ref)
                    || l.tax_minor < 0
                    || !seen.insert(&l.obligation_ref)
            })
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

/// Issue and freeze the current amounts of an existing draft.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IssueInvoice {
    /// Account that owns the draft.
    pub billing_account_ref: String,
    /// Invoice business reference.
    pub invoice_ref: String,
    /// Optional optimistic revision of the draft.
    pub expected_revision: Option<i32>,
}
