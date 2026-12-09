use billium_core::{
    CurrencyCode, Money, MoneyWire, PrefixedUlid, ProblemCode, UtcTimestamp, scan_json_strict,
};
use billium_platform::{JsonObject, valid_reference};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Deserializer};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The economic snapshot carried by a verified payment.observation.v1 delivery.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaymentObservation {
    schema: String,
    event_id: String,
    content_digest: String,
    source_lineage: String,
    partition_ref: String,
    source_sequence: i64,
    installation_ref: String,
    seller_ref: String,
    environment: String,
    /// Authenticated executor.
    pub source_authority: String,
    /// Provider account covered by the source binding.
    pub provider_account_ref: String,
    /// Provider's operation.
    pub operation_ref: String,
    operation_kind: String,
    /// Original charge of a refund detail.
    #[serde(default, deserialize_with = "present")]
    pub original_payment_ref: Option<String>,
    /// Immutable business intent binding.
    pub business_intent_ref: String,
    /// Cumulative snapshot version.
    pub operation_revision: i64,
    /// Source status at this revision.
    pub state: String,
    /// Common ISO currency of all four totals.
    pub currency: CurrencyCode,
    /// Requested amount.
    pub requested: MoneyWire,
    /// Cumulative authorization.
    pub authorized_total: MoneyWire,
    /// Cumulative capture (the detail amount on a refund).
    pub captured_total: MoneyWire,
    /// Cumulative charge refund basis.
    pub refunded_total: MoneyWire,
    #[serde(default, deserialize_with = "present")]
    provider_operation_id: Option<String>,
    evidence_ref: String,
    /// Provider instant of the observed fact.
    pub observed_at: UtcTimestamp,
    /// Source publication instant.
    pub recorded_at: UtcTimestamp,
    #[serde(default, deserialize_with = "present")]
    discrepancy: Option<Discrepancy>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Discrepancy {
    discrepancy_ref: String,
    kind: String,
    revision: i64,
    #[serde(default)]
    accepted_totals: BTreeMap<String, MoneyWire>,
    #[serde(rename = "verifiedExternalFacts", default)]
    _verified_external_facts: Vec<JsonObject>,
    #[serde(default, deserialize_with = "present")]
    resolution: Option<String>,
}

// The donor schema allows omission but rejects explicit null on optional members.
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

impl PaymentObservation {
    /// Decode the legacy envelope. The inbox additionally verifies grant, canonical bytes and content digest.
    pub fn decode(bytes: &str) -> Result<Self, ProblemCode> {
        let o: Self = scan_json_strict(bytes.as_bytes())
            .map_err(|_| ProblemCode::ValidationInvalid)?
            .decode()
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        if o.schema != "payment.observation.v1"
            || PrefixedUlid::parse(&format!("evt_{}", o.event_id)).is_err()
            || !super::valid_digest(&o.content_digest)
            || !matches!(
                o.source_authority.as_str(),
                "embedded-commerz" | "remote-billium" | "standalone-billium"
            )
            || !matches!(
                o.state.as_str(),
                "accepted-unknown" | "pending" | "succeeded" | "failed-terminal" | "cancelled"
            )
            || !matches!(
                (o.operation_kind.as_str(), &o.original_payment_ref),
                ("charge", None) | ("refund", Some(_))
            )
            || o.original_payment_ref.as_ref() == Some(&o.operation_ref)
            || o.operation_revision < 0
            || o.source_sequence <= 0
            || ![
                &o.partition_ref,
                &o.source_lineage,
                &o.installation_ref,
                &o.environment,
                &o.seller_ref,
                &o.operation_ref,
                &o.business_intent_ref,
                &o.provider_account_ref,
                &o.evidence_ref,
            ]
            .into_iter()
            .chain(o.original_payment_ref.iter())
            .chain(o.provider_operation_id.iter())
            .all(|r| valid_reference(r))
            || o.requested.0.minor <= 0
            || [
                o.requested,
                o.authorized_total,
                o.captured_total,
                o.refunded_total,
            ]
            .iter()
            .any(|m| m.0.currency != o.currency || m.0.minor < 0)
            || o.discrepancy.as_ref().is_some_and(|d| {
                d.revision < 0
                    || !valid_reference(&d.kind)
                    || !valid_reference(&d.discrepancy_ref)
                    || d.resolution.as_deref().is_some_and(|r| !valid_reference(r))
                    || d.accepted_totals
                        .values()
                        .any(|m| m.0.minor < 0 || m.0.currency != o.currency)
            })
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(o)
    }

    /// The donor ledger-material/1 identity excludes evidence and delivery metadata.
    pub fn material_digest(&self) -> Result<String, ProblemCode> {
        let discrepancy = self.discrepancy.as_ref().map(|d| {
            let accepted: BTreeMap<&String, Money> =
                d.accepted_totals.iter().map(|(k, m)| (k, m.0)).collect();
            json!({"discrepancyRef":d.discrepancy_ref,"kind":d.kind,"revision":d.revision,
                "acceptedTotals":accepted,"resolution":d.resolution})
        });
        let material = json!({"normalization":"ledger-material/1","installationRef":self.installation_ref,
            "environment":self.environment,"sellerRef":self.seller_ref,"sourceAuthority":self.source_authority,
            "providerAccountRef":self.provider_account_ref,"operationRef":self.operation_ref,"operationKind":self.operation_kind,
            "originalPaymentRef":self.original_payment_ref,"businessIntentRef":self.business_intent_ref,
            "operationRevision":self.operation_revision,"state":self.state,"currency":self.currency,
            "requested":self.requested.0,"authorized":self.authorized_total.0,"captured":self.captured_total.0,
            "refunded":self.refunded_total.0,"discrepancy":discrepancy});
        scan_json_strict(material.to_string().as_bytes())
            .and_then(|doc| doc.envelope_digest("materialDigest"))
            .map_err(|_| ProblemCode::ValidationInvalid)
    }

    /// Stable source-compatible allocation receipt for this operation revision.
    pub fn receipt_ref(&self) -> String {
        let prefix = if self.original_payment_ref.is_some() {
            "refund-detail"
        } else {
            "observation"
        };
        const ESCAPE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
            .remove(b'-')
            .remove(b'.')
            .remove(b'_')
            .remove(b'~');
        let identity = format!(
            "{}:{}",
            self.source_authority,
            utf8_percent_encode(&self.operation_ref, ESCAPE)
        );
        let reference = format!("{prefix}:{identity}#{}", self.operation_revision);
        if reference.len() <= 200 {
            reference
        } else {
            format!(
                "{prefix}:sha256:{:x}#{}",
                Sha256::digest(identity.as_bytes()),
                self.operation_revision
            )
        }
    }

    /// Identify snapshots that must never advance the available funds.
    pub fn hold_reason(&self) -> Option<&'static str> {
        if self.discrepancy.is_some() {
            Some("source_reported")
        } else if self.refunded_total.0.minor > self.captured_total.0.minor {
            Some("over_refund")
        } else if self.captured_total.0.minor > self.authorized_total.0.minor {
            Some("over_capture")
        } else {
            None
        }
    }
}
