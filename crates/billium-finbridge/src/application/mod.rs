use billium_core::{Money, StrictJson, scan_json_strict};
use billium_ports::WireSigner;
use billium_wire::{WireError, sign_json};
use serde_json::{Value, json};

use crate::{FactError, FactType, domain::Draft, ports::FactContract};

/// Immutable projection for the transactional outbox.
#[derive(Debug)]
pub struct ProjectedFact {
    kind: FactType,
    source_fact_ref: String,
    digest: String,
    economic_content_sha256: String,
    canonical_bytes: Vec<u8>,
}

impl ProjectedFact {
    /// Typed fact discriminator.
    pub fn fact_type(&self) -> FactType {
        self.kind
    }
    /// Identity of the source aggregate revision.
    pub fn source_fact_ref(&self) -> &str {
        &self.source_fact_ref
    }
    /// Digest of the transport envelope excluding its root digest member.
    pub fn digest(&self) -> &str {
        &self.digest
    }
    /// Hash of normalized economic fields, for replay classification.
    pub fn economic_content_sha256(&self) -> &str {
        &self.economic_content_sha256
    }
    /// Complete canonical wire envelope, including its transport digest.
    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical_bytes
    }
    /// Sign the same immutable bytes that will be delivered.
    pub fn signature(&self, signer: &dyn WireSigner) -> Result<String, WireError> {
        sign_json(signer, self.canonical_bytes())
    }
}

fn strict(value: &Value) -> Result<StrictJson, FactError> {
    Ok(scan_json_strict(&serde_json::to_vec(value)?)?)
}

pub(crate) fn project(
    contract: &impl FactContract,
    draft: &[u8],
) -> Result<ProjectedFact, FactError> {
    let mut envelope: Value = scan_json_strict(draft)?.decode()?;
    if !envelope.is_object()
        || ["schema", "sourceFactRef", "digest"]
            .iter()
            .any(|field| envelope.get(field).is_some())
    {
        return Err(FactError::Contract(
            "expected a draft object without generated fields".into(),
        ));
    }
    let typed: Draft = serde_json::from_value(envelope.clone())?;
    typed.validate()?;
    // These optional members admit null in the producer schema but only
    // omission expresses an unknown value in both contracts.
    for key in ["settlementChannel", "revenueRecognitionPolicy"] {
        if envelope[key].is_null()
            && let Some(object) = envelope.as_object_mut()
        {
            object.remove(key);
        }
    }
    let identity = select(
        &envelope,
        &[
            "aggregateRef",
            "environment",
            "factType",
            "installationRef",
            "revision",
            "sellerRef",
        ],
    );
    let source_fact_ref = strict(&identity)?.envelope_digest("digest")?;
    envelope["sourceFactRef"] = json!(source_fact_ref);
    envelope["schema"] = json!("billium.accounting.fact.v1");
    let digest = strict(&envelope)?.envelope_digest("digest")?;
    envelope["digest"] = json!(digest);
    contract.validate(&envelope)?;
    let economic = economic_projection(identity, &envelope, typed.money.0)?;
    Ok(ProjectedFact {
        kind: typed.fact_type,
        source_fact_ref,
        digest,
        economic_content_sha256: strict(&economic)?.envelope_digest("digest")?,
        canonical_bytes: strict(&envelope)?.canonical_bytes()?,
    })
}

fn select(value: &Value, fields: &[&str]) -> Value {
    Value::Object(
        fields
            .iter()
            .map(|&field| (field.to_owned(), value[field].clone()))
            .collect(),
    )
}

fn economic_projection(
    mut projection: Value,
    envelope: &Value,
    money: Money,
) -> Result<Value, FactError> {
    for field in [
        "buyerPartyRef",
        "billiumLegalDocId",
        "contractRef",
        "originalFactRef",
        "economicDate",
        "settlementChannel",
        "revenueRecognitionPolicy",
        "servicePeriod",
    ] {
        projection[field] = envelope[field].clone();
    }
    projection["taxContext"] = select(
        &envelope["taxContext"],
        &["taxabilityClass", "priceIncludesVat"],
    );
    projection["money"] = json!({"currency":money.currency,"minorUnits":money.minor.to_string()});
    for field in ["advancePaymentRefs", "settledAdvanceRefs"] {
        let mut keyed = Vec::new();
        for item in envelope[field].as_array().into_iter().flatten() {
            let normalized = if field == "settledAdvanceRefs" {
                select(
                    item,
                    &["docNo", "docDate", "settledGrossMinor", "sourceFactRef"],
                )
            } else {
                item.clone()
            };
            let canonical = strict(&normalized)?.canonical_bytes()?;
            let key: Vec<u16> = std::str::from_utf8(&canonical)
                .map_err(billium_core::JcsError::from)?
                .encode_utf16()
                .collect();
            keyed.push((key, normalized));
        }
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        projection[field] = Value::Array(keyed.into_iter().map(|(_, value)| value).collect());
    }
    Ok(projection)
}
