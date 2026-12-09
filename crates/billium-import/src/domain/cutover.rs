use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::valid_reference;
use serde::{Deserialize, Deserializer, Serialize};

/// Installation hosting the ledger and the specific canary seller.
#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CutoverScope {
    /// Tenant identifier.
    pub tenant: String,
    /// Installation whose financial admission will be sealed.
    pub installation: String,
    /// Seller in the canary rehearsal.
    pub seller: String,
    /// Live or test environment.
    pub environment: String,
}

/// Exact deployment and local epoch named by the authority evidence.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WriterSession {
    /// Financial-session row ID.
    #[serde(deserialize_with = "session_id")]
    pub id: PrefixedUlid,
    /// Host owner session.
    pub owner_session_ref: String,
    /// Deployment generation.
    #[serde(deserialize_with = "positive_decimal")]
    pub deployment_generation: i64,
    /// Storage attachment generation.
    #[serde(deserialize_with = "positive_decimal")]
    pub attachment_generation: i64,
    /// External routing authority epoch.
    #[serde(deserialize_with = "positive_decimal")]
    pub authority_epoch: i64,
    /// Local financial-session epoch.
    #[serde(deserialize_with = "positive_decimal")]
    pub epoch: i64,
}

fn session_id<'de, D: Deserializer<'de>>(input: D) -> Result<PrefixedUlid, D::Error> {
    let value = String::deserialize(input)?;
    PrefixedUlid::parse_with_prefix("ses", &value).map_err(serde::de::Error::custom)
}

fn positive_decimal<'de, D: Deserializer<'de>>(input: D) -> Result<i64, D::Error> {
    let value = String::deserialize(input)?;
    value
        .parse::<i64>()
        .ok()
        .filter(|number| *number > 0 && number.to_string() == value)
        .ok_or_else(|| serde::de::Error::custom("expected a positive decimal string"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct CutoverPlan {
    pub schema: String,
    pub scope: CutoverScope,
    pub source: WriterSession,
    pub target: WriterSession,
    pub evidence_digest: String,
}

impl CutoverPlan {
    pub(crate) fn validate(&self) -> Result<(), ProblemCode> {
        if self.schema != "billium.authority.cutover.v1"
            || self.source.id == self.target.id
            || self.source.owner_session_ref == self.target.owner_session_ref
            || self.source.epoch.checked_add(1) != Some(self.target.epoch)
            || self.source.authority_epoch.checked_add(1) != Some(self.target.authority_epoch)
            || !valid_reference(&self.source.owner_session_ref)
            || !valid_reference(&self.target.owner_session_ref)
            || !self
                .evidence_digest
                .strip_prefix("sha256:")
                .is_some_and(|hex| {
                    hex.len() == 64
                        && hex
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

#[derive(Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ProofKind {
    SourceFreezeCertificate,
    RetirementProof,
    ActivationCertificate,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct CutoverProof {
    pub kind: ProofKind,
    pub plan_digest: String,
    pub expires_at: UtcTimestamp,
}
