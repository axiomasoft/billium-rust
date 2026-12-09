use billium_core::{ProblemCode, UtcTimestamp, decimal_i64};
use billium_platform::{FeedCursor, JsonObject, valid_reference};
use serde::{Deserialize, Serialize};

/// Signed destination and source lineage. Host authorization binds all five fields.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveScope {
    /// Target installation.
    pub installation_ref: String,
    /// Target seller.
    pub seller_ref: String,
    /// Target environment.
    pub environment: String,
    /// Legacy installation.
    pub source_installation: String,
    /// Legacy book, stable across batches.
    pub source_book: String,
}

/// Economic identity of one revision within an authorized source book.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryKey {
    /// Name from the pinned module ownership catalog.
    pub table: String,
    /// Original primary key, including composite keys encoded by the exporter.
    pub source_id: String,
    /// Source record revision.
    #[serde(with = "decimal_i64")]
    pub revision: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Archive {
    pub schema: String,
    #[serde(flatten)]
    pub export: HistoryExport,
    pub snapshot_checksum: String,
    pub tail_checksum: String,
}

/// A sanitized, frozen selection supplied by the source-side exporter.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryExport {
    /// Source and destination coordinates.
    pub scope: ArchiveScope,
    /// Operator-visible batch identifier.
    pub batch_id: String,
    /// Frozen export cutoff.
    pub export_cutoff: UtcTimestamp,
    /// Immutable snapshot identity.
    pub snapshot_token: String,
    /// Cursor at the snapshot boundary.
    pub snapshot_cursor: FeedCursor,
    /// Last safe physical cursor scanned, including filtered pages.
    pub through_cursor: FeedCursor,
    /// Exporter's sanitization attestation.
    pub sanitization_policy: SanitizationPolicy,
    /// Frozen history rows.
    pub snapshot: Vec<HistoryRow>,
    /// Retained tail, in physical order.
    pub tail: Vec<TailEntry>,
}

/// Source-side declaration required before archival.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SanitizationPolicy {
    /// Personal data was redacted.
    pub pii_redacted: bool,
    /// Credential material was removed.
    pub secrets_stripped: bool,
    /// Version of the applied sanitization policy.
    pub policy_version: String,
}

/// One original revision, with legacy BIGINT columns exported as decimal strings.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryRow {
    /// Scoped table identity and revision.
    pub key: HistoryKey,
    /// Sanitized original column values.
    pub columns: JsonObject,
}

/// Retained event at an authenticated physical position.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TailEntry {
    /// Original source cursor.
    pub cursor: FeedCursor,
    /// Original history revision at this position.
    pub row: HistoryRow,
}

impl HistoryExport {
    pub(crate) fn validate_manifest(&self) -> Result<(), ProblemCode> {
        let policy = &self.sanitization_policy;
        if !policy.pii_redacted
            || !policy.secrets_stripped
            || ![
                &policy.policy_version,
                &self.batch_id,
                &self.snapshot_token,
                &self.scope.source_book,
                &self.scope.source_installation,
            ]
            .into_iter()
            .all(|s| valid_reference(s))
            || self.snapshot_cursor.token.is_empty()
            || self.through_cursor.token.is_empty()
            || self.through_cursor.position < self.snapshot_cursor.position
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

pub(crate) mod cutover;
