use billium_core::{DecimalId, PrefixedUlid, UtcTimestamp};
use billium_ledger::{IssueCreditNote, IssueInvoice};
use serde::{Deserialize, Serialize};

/// Command metadata injected by the trusted host around a typed input.
pub struct DocumentCommand<T> {
    /// Receipt identity for a new dispatch.
    pub id: PrefixedUlid,
    /// Host-supplied UTC issuance or approval time.
    pub at: UtcTimestamp,
    /// Input persisted by digest for idempotent retry.
    pub input: T,
}

/// The approved snapshot and numbering coordinates for a legal issue.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IssueLegalDocument {
    /// Native identity for the issued document.
    pub legal_document_ref: PrefixedUlid,
    /// Revision for the ledger business reference.
    pub document_revision: DecimalId,
    /// Approved immutable snapshot reference.
    pub finalization_ref: PrefixedUlid,
    /// Approved JCS snapshot digest returned by finalization.
    pub approved_snapshot_digest: String,
    /// Series for the new legal number.
    pub series_ref: PrefixedUlid,
    /// Explicit series period selected by the host.
    pub period_key: String,
}

/// Issue the ledger invoice and its legal document atomically.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IssueInvoiceDocument {
    /// Legal issue input.
    pub document: IssueLegalDocument,
    /// Draft ledger invoice to issue.
    pub ledger: IssueInvoice,
}

/// Apply a ledger credit note and number its linked legal document atomically.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IssueDocumentCreditNote {
    /// Legal issue input.
    pub document: IssueLegalDocument,
    /// Original legal invoice issued by the same seller.
    pub original_legal_document_ref: PrefixedUlid,
    /// Ledger correction over the original invoice.
    pub ledger: IssueCreditNote,
}

mod render;
pub use render::*;
