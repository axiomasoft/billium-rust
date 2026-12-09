use billium_core::{DecimalId, Money, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::{ExecutionRoute, valid_reference};
use serde::{Deserialize, Serialize};

/// Qualified merchant revision installed by the privileged host registry.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MerchantRevision {
    /// Merchant account whose capacity is reserved.
    pub account_ref: String,
    /// Immutable revision selected at admission.
    pub revision_ref: String,
    /// Original executor and routing epoch.
    pub route: ExecutionRoute,
    /// Credential revision for this account.
    pub credential_revision_ref: String,
    /// Opaque host locator (Billium SecretRef).
    pub credential_ref: String,
    /// Exact provider adapter qualified for the account.
    pub driver_ref: String,
    /// Host evidence of qualification for root payments in the capacity currency.
    pub qualification_evidence_ref: String,
}

impl MerchantRevision {
    /// Validate donor SecretRef grammar and required qualification evidence.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        self.route.validate()?;
        let locator = self
            .credential_ref
            .strip_prefix("secret://")
            .and_then(|s| s.split_once('/'));
        let valid_locator = locator.is_some_and(|(host, path)| {
            host.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                && !path.is_empty()
                && path
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"/_-".contains(&c))
        });
        if !valid_locator
            || ![
                &self.account_ref,
                &self.revision_ref,
                &self.credential_revision_ref,
                &self.credential_ref,
                &self.driver_ref,
                &self.qualification_evidence_ref,
            ]
            .into_iter()
            .all(|r| valid_reference(r))
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

/// Business identity and economic terms, independent of command retry keys.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaymentIntent {
    /// Originating business context.
    pub source_context: String,
    /// Stable source intent within that context.
    pub intent_ref: String,
    /// Operation selected by the origin.
    pub operation_ref: String,
    /// Merchant revision requested by the origin.
    pub merchant_revision_ref: String,
    /// Positive amount to hold.
    pub money: Money,
}

impl PaymentIntent {
    /// Validate identity before acquiring capacity.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        if self.money.minor <= 0
            || ![
                &self.source_context,
                &self.intent_ref,
                &self.operation_ref,
                &self.merchant_revision_ref,
            ]
            .into_iter()
            .all(|r| valid_reference(r))
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

/// Verified host assertion for this request, supplied outside the database transaction.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WriterLease {
    /// Independent host authorization reference.
    pub lease_ref: String,
    /// Process owner covered by the authorization.
    pub owner_session_ref: String,
    /// Host authority epoch of the verified token.
    pub authority_epoch: DecimalId,
    /// Upper bound for admitting a new reservation.
    pub expires_at: UtcTimestamp,
    /// Qualified merchant and immutable credential selection.
    pub merchant: MerchantRevision,
}

/// Original binding retained for lookup and replay.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Reservation {
    /// Execution identity assigned to the first admission.
    pub reservation_ref: PrefixedUlid,
    /// Frozen business input.
    pub intent: PaymentIntent,
    /// Writer evidence and original account selection.
    pub admission: WriterLease,
}

mod provider;
pub use provider::*;

mod callback;
pub use callback::*;

mod reconciliation;
pub use reconciliation::*;

mod fiscal;
pub use fiscal::*;
