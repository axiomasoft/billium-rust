use billium_core::{ProblemCode, scan_json_strict};
use billium_platform::JsonObject;
use serde::{Deserialize, Serialize};

use crate::{FactV1, FactV2, SourceFact};

/// Legacy and enriched usage transport contracts.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
pub enum FactSchema {
    /// usage.fact.v1.
    #[serde(rename = "usage.fact.v1")]
    V1,
    /// usage.fact.v2.
    #[serde(rename = "usage.fact.v2")]
    V2,
}

/// The minimum routing fields for authentication and a semantic receipt claim.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactIdentity {
    /// Version used to retain the original receipt shape.
    pub schema: FactSchema,
    /// Seller named by the source.
    pub seller_ref: String,
    /// Source authority.
    pub source: String,
    /// Stable source record.
    pub fact_id: String,
    /// Legacy I-JSON counter.
    pub revision: i64,
    /// Original source envelope digest.
    pub digest: String,
}

/// Checked typed fact after a new command claim.
#[derive(Deserialize)]
#[serde(tag = "schema")]
pub enum FactDocument {
    /// Legacy envelope.
    #[serde(rename = "usage.fact.v1")]
    V1(Box<FactV1>),
    /// Enriched envelope.
    #[serde(rename = "usage.fact.v2")]
    V2(Box<FactV2>),
}

impl FactDocument {
    /// Borrow the versioned fact for lookup of pinned source evidence.
    pub fn source_fact(&self) -> SourceFact<'_> {
        match self {
            Self::V1(fact) => SourceFact::V1(fact),
            Self::V2(fact) => SourceFact::V2(fact),
        }
    }
}

/// Use the workspace RFC 8785 scanner and envelope digest implementation.
pub fn digest(value: &impl Serialize, excluded: &str) -> Result<String, ProblemCode> {
    let json = serde_json::to_vec(value).map_err(|_| ProblemCode::ValidationInvalid)?;
    scan_json_strict(&json)
        .and_then(|document| document.envelope_digest(excluded))
        .map_err(|_| ProblemCode::ValidationInvalid)
}

#[derive(Serialize)]
struct Enriched<'a> {
    schema: &'static str,
    #[serde(flatten)]
    fact: &'a FactV2,
}

pub(crate) fn enriched(fact: &FactV2) -> impl Serialize + '_ {
    Enriched {
        schema: "usage.fact.v2",
        fact,
    }
}

/// Build the original receipt shape for this ingress version.
pub fn fact_receipt(
    identity: &FactIdentity,
    environment: &str,
    result: &str,
    fact_digest: &str,
) -> Result<JsonObject, ProblemCode> {
    let mut body = serde_json::json!({
        "schema": match identity.schema {
            FactSchema::V1 => "usage.receipt.v1",
            FactSchema::V2 => "usage.receipt.v2",
        },
        "result": result,
        "source": identity.source,
        "factId": identity.fact_id,
        "revision": identity.revision,
    });
    if identity.schema == FactSchema::V2 {
        let hash = digest(
            &(
                &identity.seller_ref,
                environment,
                &identity.source,
                &identity.fact_id,
                identity.revision,
            ),
            "digest",
        )?;
        body["sellerRef"] = identity.seller_ref.as_str().into();
        body["factDigest"] = fact_digest.into();
        body["receiptRef"] = hash.replacen("sha256:", "usage:", 1).into();
    }
    body["digest"] = digest(&body, "digest")?.into();
    JsonObject::encode(&body)
}
