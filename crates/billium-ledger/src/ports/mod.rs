mod settlements;
pub use settlements::*;
mod payment;
pub use payment::{AppliedPayment, ReadAppliedPayment};

use crate::DuePolicy;
use billium_core::{Money, PrefixedUlid, UtcTimestamp};
use billium_platform::JsonObject;

/// Select an obligation within one account.
pub struct ReadObligation {
    /// Billing account.
    pub account: String,
    /// Legacy obligation reference.
    pub reference: String,
}

/// Select an invoice with its ordered frozen lines.
pub struct ReadInvoice {
    /// Billing account.
    pub account: String,
    /// Legacy invoice reference.
    pub reference: String,
}

/// Current obligation and its originating terms.
#[derive(Debug)]
pub struct Obligation {
    /// Internal stable identity.
    pub id: PrefixedUlid,
    /// Business reference.
    pub obligation_ref: String,
    /// Original economic basis.
    pub basis_ref: String,
    /// Debtor.
    pub customer_ref: String,
    /// Charged component.
    pub component_ref: String,
    /// Original terms digest.
    pub terms_digest: String,
    /// Current payment status.
    pub status: String,
    /// Current outstanding amount.
    pub open: Money,
    /// Linked invoice business reference, if billed.
    pub invoice_ref: Option<String>,
    /// Current revision.
    pub revision: i32,
    /// Source due policy with its evidence.
    pub due_policy: Option<DuePolicy>,
}

/// An invoice line in its original position.
#[derive(Debug)]
pub struct InvoiceLine {
    /// Source obligation.
    pub obligation_ref: String,
    /// Gross amount.
    pub amount: Money,
    /// Tax included in gross.
    pub tax: Money,
    /// Frozen source details.
    pub snapshot: JsonObject,
}

/// Consistent invoice header and lines.
#[derive(Debug)]
pub struct Invoice {
    /// Invoice business reference.
    pub invoice_ref: String,
    /// Lifecycle status.
    pub status: String,
    /// Current revision.
    pub revision: i32,
    /// Issue instant on a frozen invoice.
    pub issued_at: Option<UtcTimestamp>,
    /// Total gross amount.
    pub total: Money,
    /// Current outstanding amount after financial credits.
    pub open: Money,
    /// Included tax.
    pub tax: Money,
    /// Amount excluding tax.
    pub subtotal: Money,
    /// Buyer and tax snapshot.
    pub snapshot: JsonObject,
    /// Lines in input order.
    pub lines: Vec<InvoiceLine>,
}

/// Position issued by the due-obligations query.
#[derive(Debug, Clone)]
pub struct DueCursor {
    /// Digest binding the position to its tenant, seller, account and instant.
    pub binding: String,
    /// Last due instant.
    pub due_at: UtcTimestamp,
    /// Tie breaker within the same due instant.
    pub id: PrefixedUlid,
}

/// List open obligations due and eligible by the supplied instant.
pub struct DueObligations {
    /// Authenticated seller's billing account.
    pub account: String,
    /// Cutoff for both due and eligibility dates.
    pub as_of: UtcTimestamp,
    /// Page size, from 1 through 1000.
    pub limit: u16,
    /// Continuation of the same selection.
    pub after: Option<DueCursor>,
}

/// Ordered eligible obligations and optional continuation.
#[derive(Debug)]
pub struct DuePage {
    /// Matching obligations.
    pub obligations: Vec<Obligation>,
    /// Position for a further page.
    pub next: Option<DueCursor>,
}

/// Financial correction history for an account's invoice, including prior line adjustments.
pub struct ReadInvoiceCorrections {
    /// Owning account.
    pub account: String,
    /// Invoice business reference.
    pub invoice_ref: String,
}

/// Immutable economic source for later fact projection.
#[derive(Debug)]
pub struct CorrectionEntry {
    /// Command receipt which committed this entry.
    pub receipt_id: PrefixedUlid,
    /// Receipt of the original issue, for post-issue corrections.
    pub issue_receipt_id: Option<PrefixedUlid>,
    /// Event or transition type.
    pub kind: String,
    /// Source instant supplied by the host.
    pub occurred_at: UtcTimestamp,
    /// Canonical source evidence, including original references and exact amounts.
    pub evidence: JsonObject,
}
