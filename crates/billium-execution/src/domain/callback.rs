use billium_core::{Money, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::valid_reference;
use serde::{Deserialize, Serialize};

/// Immutable archive receipt supplied by the host queue. The original signed
/// bytes stay in the secure callback archive, including transport headers.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchivedCallback {
    /// Qualified route used to receive the original.
    pub merchant_revision_ref: String,
    /// Host archive handle scoped to the tenant, seller and route.
    pub secure_payload_ref: String,
    /// SHA-256 of the original archived frame.
    pub payload_digest: String,
    /// Event identifier reported at intake. Verification must corroborate it.
    pub provider_event_id: String,
}

/// Durable queue work identity returned at intake and consumed by the reducer.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReduceCallback {
    /// Immutable evidence row.
    pub evidence_ref: PrefixedUlid,
}

/// A successful immediate charge authenticated by the qualified merchant driver.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VerifiedCharge {
    /// Event identity authenticated in the archived frame.
    pub provider_event_id: String,
    /// Provider economic identity independent of event and delivery keys.
    pub stable_effect_id: String,
    /// Signed operation identity.
    pub operation_ref: String,
    /// Signed account identity.
    pub merchant_account_ref: String,
    /// Actual confirmed amount.
    pub money: Money,
    /// Provider time of the effect.
    pub observed_at: UtcTimestamp,
}

impl VerifiedCharge {
    /// Tie authenticated material to the retained delivery and frozen attempt.
    pub fn validate(
        &self,
        evidence: &ArchivedCallback,
        root: &super::Reservation,
    ) -> Result<(), ProblemCode> {
        if self.provider_event_id != evidence.provider_event_id
            || self.merchant_account_ref != root.admission.merchant.account_ref
            || evidence.merchant_revision_ref != root.admission.merchant.revision_ref
            || self.operation_ref != root.intent.operation_ref
            || self.money != root.intent.money
            || self.money.minor <= 0
            || !valid_reference(&self.stable_effect_id)
        {
            return Err(ProblemCode::ObservationConflict);
        }
        Ok(())
    }
}
