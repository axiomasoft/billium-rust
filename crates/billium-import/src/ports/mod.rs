use crate::HistoryKey;
use billium_core::{PrefixedUlid, UtcTimestamp};
use billium_platform::JsonObject;

/// Source-signed local archive supplied to preview and apply.
#[derive(Clone)]
pub struct SignedArchive {
    /// Original bytes, before strict JSON validation.
    pub bytes: Vec<u8>,
    /// Source signature header.
    pub signature: String,
}

/// Read-only validation request.
pub struct PreviewHistory(pub SignedArchive);

/// Import a snapshot using the operator-approved preview digest.
pub struct ApplyHistory {
    /// Candidate command receipt.
    pub id: PrefixedUlid,
    /// Injected publication time.
    pub received_at: UtcTimestamp,
    /// Immutable snapshot and tail.
    pub archive: SignedArchive,
    /// Approved digest from a previously verified preview.
    pub expected_digest: String,
}

/// Historical row returned by a scoped semantic lookup.
#[derive(Debug, PartialEq, Eq)]
pub struct ArchivedRow {
    /// Stable Rust alias across batches and revisions of the source identity.
    pub alias: PrefixedUlid,
    /// Exact canonical source columns, including source references.
    pub columns: JsonObject,
    /// Missing evidence prevents use of the row in recovery.
    pub quarantine_reason: Option<String>,
    /// Source identity and revision.
    pub key: HistoryKey,
}

/// Select an approved frozen archive by its batch and complete signed-content digest.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReconcileHistory {
    /// Original batch within the authorized source book.
    pub batch_id: String,
    /// Operator-approved checksum.
    pub archive_digest: String,
}

/// Complete a previously committed snapshot from its durable, signed tail.
pub struct ResumeHistory {
    /// Fresh candidate command identity.
    pub id: PrefixedUlid,
    /// Host clock for the completion publication.
    pub received_at: UtcTimestamp,
    /// Frozen batch selected by the operator.
    pub batch: ReconcileHistory,
}
