mod reconciliation;
pub use reconciliation::barrier_report;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use billium_core::{
    CurrencyCode, DecimalId, PrefixedUlid, ProblemCode, UtcTimestamp, decimal_i64, scan_json_strict,
};
use billium_platform::{JsonObject, ReceiptResult, valid_reference};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    HistoryKey,
    domain::{ArchiveScope, HistoryExport, HistoryRow},
};

/// Snapshot decisions and the verified archive retained for recovery.
pub struct HistoryPreview {
    /// Exact JCS archive, including ordered tail and both original cursor tokens.
    pub canonical: String,
    /// SHA-256 of the entire canonical archive.
    pub digest: String,
    /// Immutable source batch identity.
    pub batch_id: String,
    /// Source snapshot instant.
    pub export_cutoff: UtcTimestamp,
    /// Last authenticated physical scan position.
    pub through_cursor: billium_platform::FeedCursor,
    /// Retained revisions in physical order, including snapshot overlaps.
    pub tail: Vec<PreparedRow>,
    /// Unique snapshot revisions in deterministic source-key order.
    pub rows: Vec<PreparedRow>,
}

/// One checked historical identity and its original contents.
pub struct PreparedRow {
    /// Book-local source key.
    pub key: HistoryKey,
    /// Stable target reference.
    pub alias: PrefixedUlid,
    /// Source columns with exact money and original document numbers.
    pub columns: JsonObject,
    /// Durable disposition for insufficient evidence.
    pub quarantine_reason: Option<&'static str>,
}

#[derive(Deserialize)]
struct Catalog {
    modules: Vec<Owner>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Owner {
    owned_tables: Vec<String>,
}

fn tables() -> Result<&'static BTreeSet<String>, ProblemCode> {
    static TABLES: OnceLock<Result<BTreeSet<String>, ProblemCode>> = OnceLock::new();
    TABLES
        .get_or_init(|| {
            let catalog: Catalog = serde_json::from_str(include_str!(
                "../../../../contracts/reference/billium/specs/modules.json"
            ))
            .map_err(|_| ProblemCode::LookupUnavailable)?;
            Ok(catalog
                .modules
                .into_iter()
                .flat_map(|m| m.owned_tables)
                .collect())
        })
        .as_ref()
        .map_err(|e| *e)
}

pub(crate) fn canonical(value: &impl Serialize) -> Result<Vec<u8>, ProblemCode> {
    let bytes = serde_json::to_vec(value).map_err(|_| ProblemCode::ValidationInvalid)?;
    scan_json_strict(&bytes)
        .and_then(|d| d.canonical_bytes())
        .map_err(|_| ProblemCode::ValidationInvalid)
}

pub(crate) fn checksum(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

impl HistoryPreview {
    pub(crate) fn build(archive: HistoryExport, bytes: Vec<u8>) -> Result<Self, ProblemCode> {
        archive.validate_manifest()?;
        let mut previous = archive.snapshot_cursor.position;
        for entry in &archive.tail {
            if entry.cursor.token.is_empty()
                || entry.cursor.position <= previous
                || entry.cursor.position > archive.through_cursor.position
            {
                return Err(ProblemCode::ValidationInvalid);
            }
            previous = entry.cursor.position;
            validate_source(&entry.row, &archive.scope)?;
        }
        let mut rows = BTreeMap::<HistoryKey, PreparedRow>::new();
        for row in archive.snapshot {
            validate_source(&row, &archive.scope)?;
            if let Some(old) = rows.get(&row.key) {
                if old.columns != row.columns {
                    return Err(ProblemCode::IdempotencyConflict);
                }
                continue;
            }
            rows.insert(row.key.clone(), prepare_row(&archive.scope, row)?);
        }
        let tail = archive
            .tail
            .into_iter()
            .map(|entry| prepare_row(&archive.scope, entry.row))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            digest: checksum(&bytes),
            canonical: String::from_utf8(bytes).map_err(|_| ProblemCode::ValidationInvalid)?,
            batch_id: archive.batch_id,
            export_cutoff: archive.export_cutoff,
            through_cursor: archive.through_cursor,
            tail,
            rows: rows.into_values().collect(),
        })
    }
}

fn prepare_row(scope: &ArchiveScope, row: HistoryRow) -> Result<PreparedRow, ProblemCode> {
    Ok(PreparedRow {
        alias: alias(scope, &row.key)?,
        quarantine_reason: disposition(&row),
        key: row.key,
        columns: row.columns,
    })
}

fn alias(scope: &ArchiveScope, key: &HistoryKey) -> Result<PrefixedUlid, ProblemCode> {
    let hash = Sha256::digest(canonical(&(scope, &key.table, &key.source_id))?);
    let mut time = [0; 8];
    time[2..].copy_from_slice(&hash[..6]);
    let mut entropy = [0; 8];
    entropy.copy_from_slice(&hash[8..16]);
    let prefix = match key.table.as_str() {
        "billium_idempotency_receipt" => "cmd",
        "billium_document_legal" => "doc",
        "billium_allocation" => "alc",
        _ => "his",
    };
    PrefixedUlid::from_parts(
        prefix,
        u64::from_be_bytes(time),
        u16::from_be_bytes([hash[6], hash[7]]),
        u64::from_be_bytes(entropy),
    )
    .map_err(|_| ProblemCode::ValidationInvalid)
}

fn validate_source(row: &HistoryRow, scope: &ArchiveScope) -> Result<(), ProblemCode> {
    if row.key.revision < 0
        || !tables()?.contains(&row.key.table)
        || !valid_reference(&row.key.source_id)
    {
        return Err(ProblemCode::ValidationInvalid);
    }
    let columns: serde_json::Value = row.columns.decode()?;
    for (field, expected) in [
        ("seller_ref", &scope.seller_ref),
        ("environment", &scope.environment),
        ("installation_ref", &scope.source_installation),
    ] {
        if columns
            .get(field)
            .is_some_and(|v| v.as_str() != Some(expected))
        {
            return Err(ProblemCode::AuthDenied);
        }
    }
    if columns
        .get("id")
        .is_some_and(|id| id.as_str() != Some(&row.key.source_id))
    {
        return Err(ProblemCode::ValidationInvalid);
    }
    if columns.as_object().is_none_or(|fields| {
        fields.iter().any(|(name, value)| {
            (name.ends_with("_id") || name.ends_with("_minor") || name == "cursor_seq")
                && !(value.is_null() || value.is_string())
        })
    }) {
        return Err(ProblemCode::ValidationInvalid);
    }
    Ok(())
}

pub(crate) fn has_secret(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(fields) => fields.iter().any(|(key, value)| {
            matches!(
                key.replace(['_', '-', ' '], "")
                    .to_ascii_lowercase()
                    .as_str(),
                "apikey"
                    | "apisecret"
                    | "pspcredential"
                    | "clientsecret"
                    | "bearertoken"
                    | "signingsecret"
                    | "secretkey"
                    | "providersecret"
                    | "oauthtoken"
                    | "privatekey"
                    | "password"
                    | "webhooksecret"
                    | "sourcecredential"
                    | "accesstoken"
                    | "refreshtoken"
            ) || has_secret(value)
        }),
        serde_json::Value::Array(items) => items.iter().any(has_secret),
        _ => false,
    }
}

#[derive(Deserialize)]
struct LegacyAllocation {
    #[serde(with = "decimal_i64")]
    amount_minor: i64,
    currency: CurrencyCode,
    obligation_id: DecimalId,
    payment_id: Option<DecimalId>,
    customer_credit_id: Option<DecimalId>,
    reverses_id: Option<DecimalId>,
    receipt_ref: String,
}

#[derive(Deserialize)]
struct LegacyDocument {
    legal_number: String,
    legal_document_ref: String,
    sequence_number: DecimalId,
}

#[derive(Deserialize)]
struct LegacyReceipt {
    command_kind: String,
    command_key: String,
    digest: String,
    outcome: String,
    result: ReceiptResult,
}

fn disposition(row: &HistoryRow) -> Option<&'static str> {
    let valid = match row.key.table.as_str() {
        "billium_allocation" => row.columns.decode::<LegacyAllocation>().is_ok_and(|a| {
            let money = billium_core::Money::new(a.amount_minor, a.currency);
            a.obligation_id.get() > 0
                && a.payment_id.is_some() != a.customer_credit_id.is_some()
                && money.minor != 0
                && money.minor != i64::MIN
                && (money.minor < 0) == a.reverses_id.is_some()
                && valid_reference(&a.receipt_ref)
        }),
        "billium_document_legal" => row.columns.decode::<LegacyDocument>().is_ok_and(|d| {
            valid_reference(&d.legal_number)
                && valid_reference(&d.legal_document_ref)
                && d.sequence_number.get() > 0
        }),
        "billium_idempotency_receipt" => row.columns.decode::<LegacyReceipt>().is_ok_and(|r| {
            valid_reference(&r.command_key)
                && valid_reference(&r.command_kind)
                && valid_reference(&r.digest)
                && matches!(
                    (r.outcome.as_str(), r.result),
                    ("accepted", ReceiptResult::Accepted { .. })
                        | ("refused", ReceiptResult::Refused(_))
                )
        }),
        "billium_import_mapping" => row.columns.decode::<LegacyMapping>().is_ok_and(|m| {
            matches!(m.status.as_str(), "active" | "tombstoned" | "superseded")
                && matches!(
                    m.record_kind.as_str(),
                    "proven_obligation"
                        | "proven_invoice_history"
                        | "proven_payment_evidence"
                        | "proven_refund_evidence"
                        | "proven_allocation"
                        | "nonfinancial_agreement_reference"
                )
                && valid_reference(&m.source_record_id)
                && valid_reference(&m.source_fact_ref)
        }),
        _ => true,
    };
    (!valid).then_some("import.missing_authoritative_evidence")
}

#[derive(Deserialize)]
struct LegacyMapping {
    status: String,
    record_kind: String,
    source_record_id: String,
    source_fact_ref: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FIXTURE: &[u8] = include_bytes!("../../../../conformance/import/ledger-history.json");

    #[test]
    fn preview_preserves_quarantine_and_rejects_foreign_or_unlisted_rows()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut export: HistoryExport = serde_json::from_slice(FIXTURE)?;
        assert_eq!(tables()?.len(), 153);
        let mut row = export.snapshot.remove(1);
        assert!(disposition(&row).is_none());
        row.columns =
            JsonObject::encode(&json!({"amount_minor":"2000","receipt_ref":"allocation:a1"}))?;
        assert_eq!(
            disposition(&row),
            Some("import.missing_authoritative_evidence")
        );
        row.columns = JsonObject::encode(&json!({"seller_ref":"seller-b"}))?;
        assert_eq!(
            validate_source(&row, &export.scope),
            Err(ProblemCode::AuthDenied)
        );
        row.columns = JsonObject::encode(&json!({"payment_id":123}))?;
        assert_eq!(
            validate_source(&row, &export.scope),
            Err(ProblemCode::ValidationInvalid)
        );
        row.key.table = "foreign_table".into();
        row.columns = JsonObject::encode(&json!({}))?;
        assert_eq!(
            validate_source(&row, &export.scope),
            Err(ProblemCode::ValidationInvalid)
        );
        Ok(())
    }

    #[test]
    fn source_manifest_requires_redaction_and_ordered_cursors()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut export: HistoryExport = serde_json::from_slice(FIXTURE)?;
        export.sanitization_policy.pii_redacted = false;
        assert_eq!(
            export.validate_manifest(),
            Err(ProblemCode::ValidationInvalid)
        );
        export.sanitization_policy.pii_redacted = true;
        export.through_cursor.position = Default::default();
        assert_eq!(
            export.validate_manifest(),
            Err(ProblemCode::ValidationInvalid)
        );
        assert!(has_secret(
            &json!({"evidence":[{"client-secret":"redacted"}]})
        ));
        Ok(())
    }
}
