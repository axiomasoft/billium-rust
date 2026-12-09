use std::collections::BTreeSet;

use billium_core::{
    BusinessDate, DecimalId, PrefixedUlid, ProblemCode, RoundingMode, UtcTimestamp, WireMoney,
};
use billium_ledger::{InvoiceTotals, valid_digest};
use billium_platform::{JsonObject, valid_reference};
use serde::{Deserialize, Serialize};

/// Document types numbered by this issuer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentType {
    /// Original billing invoice.
    Invoice,
    /// Credit note linked to an original invoice document.
    CreditNote,
}

impl DocumentType {
    /// Stable source identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Invoice => "invoice",
            Self::CreditNote => "credit_note",
        }
    }
}

/// Immutable seller profile for a legal entity revision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocumentProfile {
    /// Profile identity, shared by successive immutable versions.
    pub profile_ref: PrefixedUlid,
    /// Version used when approving a snapshot.
    pub version: DecimalId,
    /// Seller legal entity revision used by the numbering series.
    pub legal_entity_revision: DecimalId,
    /// Document types supported by this profile.
    pub supported_types: Vec<DocumentType>,
    /// Seller identity and legal details frozen on the profile.
    pub seller_snapshot: JsonObject,
}

/// Period partition configured for a series.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeriesPeriodPolicy {
    /// One continuous counter.
    None,
    /// One counter per calendar year.
    Yearly,
    /// One counter per calendar month.
    Monthly,
}

/// One period of an issuer's numbering series.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocumentSeries {
    /// Series identity, shared by successive periods.
    pub series_ref: PrefixedUlid,
    /// The legal document type admitted by this series.
    pub document_type: DocumentType,
    /// Year, month or the literal NONE.
    pub period_key: String,
    /// How counters are partitioned by period.
    pub period_policy: SeriesPeriodPolicy,
    /// Timezone in which the named period is selected.
    pub timezone: String,
    /// Prefix included in each formatted number.
    pub prefix: String,
    /// Minimum width of the sequence component.
    pub padding: u8,
    /// Seller legal entity revision admitted by the series.
    pub legal_entity_revision: DecimalId,
}

impl DocumentSeries {
    /// Validate series configuration before installation.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        let period = &self.period_key;
        let valid_period = match self.period_policy {
            SeriesPeriodPolicy::None => period == "NONE",
            SeriesPeriodPolicy::Yearly => {
                period.len() == 4 && period.bytes().all(|b| b.is_ascii_digit())
            }
            SeriesPeriodPolicy::Monthly => {
                period.len() == 7 && BusinessDate::parse(&format!("{period}-01")).is_ok()
            }
        };
        if !valid_period
            || self.series_ref.prefix() != "ser"
            || !(1..=18).contains(&self.padding)
            || !valid_reference(&self.prefix)
            || self.prefix.len() > 40
            || jiff::tz::TimeZone::get(&self.timezone).is_err()
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }

    /// Format an allocated number using the donor's minimum-width rule.
    pub fn legal_number(&self, sequence: DecimalId) -> String {
        let width = usize::from(self.padding);
        let sequence = sequence.get();
        let prefix = &self.prefix;
        let period = &self.period_key;
        if period == "NONE" {
            format!("{prefix}-{sequence:0width$}")
        } else {
            format!("{prefix}-{period}-{sequence:0width$}")
        }
    }
}

/// Approved amounts and stable reference of a billing document line.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocumentLine {
    /// The corresponding ledger obligation.
    pub obligation_ref: String,
    /// Exact pre-tax amount.
    pub net: WireMoney,
    /// Exact approved tax.
    pub tax: WireMoney,
}

/// Finalization snapshot supplied by the billing host after tax approval.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocumentFinalization {
    /// Immutable snapshot identity.
    pub finalization_ref: PrefixedUlid,
    /// Type of legal document this snapshot can issue.
    pub document_type: DocumentType,
    /// Ledger invoice or credit-note reference.
    pub economic_ref: String,
    /// Revision of the source billing basis.
    pub basis_revision: DecimalId,
    /// Digest of the source billing basis.
    pub basis_digest: String,
    /// Selected immutable seller profile.
    pub profile_ref: PrefixedUlid,
    /// Selected profile version.
    pub profile_version: DecimalId,
    /// Buyer data as approved for the document.
    pub buyer_snapshot: JsonObject,
    /// Terms as approved for the document.
    pub terms_snapshot: JsonObject,
    /// Tax evidence supplied by the host.
    pub tax_snapshot: JsonObject,
    /// Explicit rounding policy used to approve the amounts.
    pub rounding_mode: RoundingMode,
    /// Ordered, frozen basis lines.
    pub lines: Vec<DocumentLine>,
}

impl DocumentFinalization {
    /// Validate the basis and sum exact minor units with currency checks.
    pub fn totals(&self) -> Result<InvoiceTotals, ProblemCode> {
        if self.finalization_ref.prefix() != "fin"
            || self.profile_ref.prefix() != "dpr"
            || !valid_reference(&self.economic_ref)
            || !valid_digest(&self.basis_digest)
            || !(1..=500).contains(&self.lines.len())
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        let mut refs = BTreeSet::new();
        for line in &self.lines {
            if !valid_reference(&line.obligation_ref)
                || !refs.insert(&line.obligation_ref)
                || line.net.minor < 0
            {
                return Err(ProblemCode::ValidationInvalid);
            }
            if line.net.currency != line.tax.currency {
                return Err(ProblemCode::MoneyCurrencyMismatch);
            }
        }
        let amounts = self
            .lines
            .iter()
            .map(|line| {
                let gross = line
                    .net
                    .checked_add(line.tax)
                    .map_err(|_| ProblemCode::ValidationInvalid)?;
                Ok((gross, line.tax.minor))
            })
            .collect::<Result<Vec<_>, ProblemCode>>()?;
        InvoiceTotals::from_lines(amounts)
    }
}

/// Stable wire fields for an issued billing document.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegalDocument {
    /// Legacy BIGINT identifier, encoded as a decimal string.
    pub billium_legal_doc_id: DecimalId,
    /// Native legal document identity.
    pub legal_document_ref: PrefixedUlid,
    /// Kind of document.
    pub document_type: DocumentType,
    /// Invoice or credit-note business identity.
    pub economic_ref: String,
    /// Document revision under its economic identity.
    pub document_revision: DecimalId,
    /// Original immutable invoice document for a credit note.
    pub original_legal_document_ref: Option<PrefixedUlid>,
    /// Frozen basis associated with this document.
    pub finalization_ref: PrefixedUlid,
    /// Digest verified before issuance.
    pub approved_snapshot_digest: String,
    /// Number recorded in the journal.
    #[serde(flatten)]
    pub number: AllocatedNumber,
    /// Document net.
    pub subtotal: WireMoney,
    /// Document tax.
    pub tax: WireMoney,
    /// Document gross.
    pub total: WireMoney,
    /// Receipt lookup reference.
    pub receipt_ref: String,
}

/// Immutable allocation journal entry.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocatedNumber {
    /// Numbering series identity.
    pub series_ref: PrefixedUlid,
    /// Series period partition.
    pub period_key: String,
    /// Positive numeric portion of the legal number.
    pub sequence_number: DecimalId,
    /// Number rendered from the series configuration.
    pub legal_number: String,
    /// Issuance instant in UTC.
    pub issued_at: UtcTimestamp,
}

/// Journal record identifying both the allocation and the document that owns it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NumberJournalEntry {
    /// Legal document that owns the allocated number.
    pub legal_document_ref: PrefixedUlid,
    /// Number and series at allocation.
    #[serde(flatten)]
    pub number: AllocatedNumber,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn donor_series_format_and_exact_wire_ids() -> Result<(), Box<dyn std::error::Error>> {
        let mut series = DocumentSeries {
            series_ref: PrefixedUlid::from_parts("ser", 0, 0, 1)?,
            document_type: DocumentType::Invoice,
            period_key: "2026".into(),
            period_policy: SeriesPeriodPolicy::Yearly,
            timezone: "UTC".into(),
            prefix: "INV".into(),
            padding: 6,
            legal_entity_revision: DecimalId::new(1)?,
        };
        series.validate()?;
        assert_eq!(series.legal_number(DecimalId::new(1)?), "INV-2026-000001");
        let large = DecimalId::new(i64::MAX)?;
        assert_eq!(series.legal_number(large), "INV-2026-9223372036854775807");
        assert_eq!(serde_json::to_string(&large)?, "\"9223372036854775807\"");
        series.period_key = "NONE".into();
        series.period_policy = SeriesPeriodPolicy::None;
        series.validate()?;
        assert_eq!(series.legal_number(DecimalId::new(1)?), "INV-000001");
        Ok(())
    }
}

mod render;
pub use render::*;
