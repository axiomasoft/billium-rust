use billium_core::{ProblemCode, UtcTimestamp};
use serde::{Deserialize, Serialize};

/// Opaque fact lineage and version, under an authenticated seller scope.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FactKey {
    /// Seller named by the source.
    pub seller_ref: String,
    /// Authorized source.
    pub source: String,
    /// Stable source fact identity.
    pub fact_id: String,
    /// Legacy I-JSON revision counter.
    pub revision: i64,
    /// Metric identity.
    pub metric_ref: String,
    /// Immutable metric version.
    pub metric_version: String,
    /// Metered unit.
    pub unit: String,
}

/// Half-open interval covered by a single attribution mapping and billing period.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Interval {
    /// Inclusive start.
    pub start: UtcTimestamp,
    /// Exclusive end.
    pub end: UtcTimestamp,
}

/// Legacy fact semantics.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Semantics {
    /// An additive contribution.
    Additive,
    /// A sampled gauge.
    Gauge,
    /// A distinct membership contribution.
    Distinct,
}

/// Collector identity and upstream reference.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Provenance {
    /// Collector identity.
    pub collector: String,
    /// Collector version.
    pub version: String,
    /// Original source record.
    pub source_ref: String,
    /// Digest of the source record, mandatory after enrichment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_digest: Option<String>,
}

/// Legacy input that requires a pinned host snapshot before admission.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FactV1 {
    /// Source and metric identity.
    #[serde(flatten)]
    pub key: FactKey,
    /// Legacy subject.
    pub subject_ref: String,
    /// Legacy value semantics.
    pub semantics: Semantics,
    /// Exact decimal from the source.
    pub quantity: String,
    /// Usage interval.
    pub interval: Interval,
    /// Event time.
    pub event_at: UtcTimestamp,
    /// Collector time retained with the original input.
    pub observed_at: UtcTimestamp,
    /// Original collector details.
    pub provenance: Provenance,
    /// Referenced legacy fact for a correction.
    pub corrects_fact_id: Option<String>,
    /// Declared input digest.
    pub digest: String,
}

/// Attribution carried by the fact and pinned by the host.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attribution {
    /// Commercial customer.
    pub customer_ref: String,
    /// Billing account at event time.
    pub billing_account_ref: String,
    /// Metered subject.
    pub subject_ref: String,
    /// Billable component.
    pub component_ref: String,
    /// Agreement at event time.
    pub agreement_ref: String,
    /// Immutable agreement revision.
    pub agreement_revision: i64,
    /// Attribution policy version.
    pub attribution_version: String,
    /// Effective time of the attribution.
    pub effective_at: UtcTimestamp,
}

/// Trusted, time-bounded mapping and period evidence.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AttributionSnapshot {
    /// Seller owning the mapping.
    pub seller_ref: String,
    /// Original attribution.
    pub attribution: Attribution,
    /// Immutable host mapping revision.
    pub mapping_ref: String,
    /// Mapping range.
    pub validity: Interval,
    /// Immutable billing period reference.
    pub period_ref: String,
    /// Billing period range.
    pub period: Interval,
}

/// Exact typed value supplied by an enriched source.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum UsageValue {
    /// Decimal contribution or sample.
    Decimal {
        /// Nonnegative exact decimal string.
        quantity: String,
    },
    /// One count contribution.
    Count {
        /// The wire value must be `"1"`.
        quantity: String,
    },
    /// Member evidence supplied by the source.
    Members {
        /// Nonempty collection of stable member references.
        members: Vec<String>,
    },
}

/// Grouping dimension and value.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Dimension {
    /// Dimension configured by the metric.
    pub name: String,
    /// Dimension value at event time.
    pub value: String,
}

/// The exclusive gross/net stream for a commercial basis.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BillableStream {
    /// Gross usage or normalized net billable.
    pub mode: String,
    /// Stream exclusivity policy version.
    pub policy: String,
    /// Commercial basis owning the stream.
    pub commercial_basis_ref: String,
    /// Normalization identity.
    pub normalization_ref: String,
}

/// A replacement of the immediately previous revision.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Correction {
    /// Source correction identity.
    pub correction_ref: String,
    /// Prior revision being replaced.
    pub supersedes_revision: i64,
    /// Digest of the predecessor's normalized body.
    pub original_fact_digest: String,
}

/// Enriched usage fact with complete attribution and provenance.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FactV2 {
    /// Source and metric identity.
    #[serde(flatten)]
    pub key: FactKey,
    /// Immutable metric configuration digest.
    pub metric_digest: String,
    /// Attribution asserted by the source.
    pub attribution: Attribution,
    /// Usage interval.
    pub interval: Interval,
    /// Event time.
    pub event_at: UtcTimestamp,
    /// Intake time.
    pub received_at: UtcTimestamp,
    /// Exact contributed value.
    pub value: UsageValue,
    /// Ordered grouping dimensions.
    pub grouping: Vec<Dimension>,
    /// Gross or normalized net stream.
    pub billable_stream: BillableStream,
    /// Original provenance.
    pub provenance: Provenance,
    /// Revision binding for a correction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correction: Option<Correction>,
    /// Digest of this body.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub digest: String,
}

impl FactV2 {
    /// Exact quantity at scale 9. Distinct facts carry member evidence.
    pub fn scaled_quantity(&self) -> Result<Option<i128>, ProblemCode> {
        match &self.value {
            UsageValue::Decimal { quantity } | UsageValue::Count { quantity } => {
                scaled_quantity(quantity, false).map(Some)
            }
            UsageValue::Members { .. } => Ok(None),
        }
    }
}

/// Reducer family named by the immutable metric version.
#[derive(Clone, Copy, Debug)]
pub enum MetricModel {
    /// Sum decimal contributions.
    AdditiveSum,
    /// Count one per contribution.
    AdditiveCount,
    /// Gauge samples.
    Gauge,
    /// Exact distinct membership.
    ExactDistinct,
}

pub(crate) fn scaled_quantity(raw: &str, legacy: bool) -> Result<i128, ProblemCode> {
    let (whole, fraction) = match raw.split_once('.') {
        Some((whole, fraction)) if !fraction.is_empty() => (whole, fraction),
        None => (raw, ""),
        _ => return Err(ProblemCode::ValidationInvalid),
    };
    if whole.is_empty()
        || whole.len() > 24
        || (whole.len() > 1 && whole.starts_with('0'))
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(ProblemCode::ValidationInvalid);
    }
    let significant = if legacy {
        fraction.trim_end_matches('0')
    } else {
        fraction
    };
    if significant.len() > 9 {
        return Err(ProblemCode::ValidationInvalid);
    }
    let digits = format!("{whole}{significant:0<9}");
    digits.parse().map_err(|_| ProblemCode::ValidationInvalid)
}

#[cfg(test)]
mod tests {
    use super::scaled_quantity;

    #[test]
    fn quantities_scale_to_nine_exact_fraction_digits() {
        for (raw, scaled) in [
            ("0", 0),
            ("1", 1_000_000_000),
            ("1.5", 1_500_000_000),
            ("0.000000001", 1),
            ("12.000000001", 12_000_000_001),
            (
                "999999999999999999999999.999999999",
                999_999_999_999_999_999_999_999_999_999_999,
            ),
        ] {
            assert_eq!(scaled_quantity(raw, false), Ok(scaled), "{raw}");
            assert_eq!(scaled_quantity(raw, true), Ok(scaled), "legacy {raw}");
        }
    }

    #[test]
    fn only_the_legacy_codec_drops_trailing_zeros_beyond_scale_nine() {
        assert_eq!(scaled_quantity("1.5000000000", true), Ok(1_500_000_000));
        assert!(scaled_quantity("1.5000000000", false).is_err());
        for legacy in [false, true] {
            assert!(scaled_quantity("1.0000000001", legacy).is_err());
        }
    }

    #[test]
    fn non_canonical_or_signed_spellings_are_rejected() {
        for raw in [
            "",
            ".",
            "1.",
            ".5",
            "01",
            "00.1",
            "-1",
            "+1",
            "1e3",
            " 1",
            "1 ",
            "1,5",
            "0x1",
            "١",
            "1.5.0",
            "1000000000000000000000000",
        ] {
            for legacy in [false, true] {
                assert!(
                    scaled_quantity(raw, legacy).is_err(),
                    "{raw:?} legacy={legacy}"
                );
            }
        }
    }
}
