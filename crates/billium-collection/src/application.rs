mod dunning;
pub use dunning::*;

use crate::{ConsentBinding, ConsentKey, ConsentPurpose, RevokeConsent};
use billium_core::{Money, PrefixedUlid};
use serde::{Deserialize, Serialize};

/// Host-authenticated collection command, carried by the execution command envelope.
pub enum CollectionAction {
    /// Install or supersede an immutable binding.
    Bind(Box<ConsentBinding>),
    /// Close the consent against all future charges.
    Revoke(RevokeConsent),
    /// Size a collection debit against the current debt and consent.
    Authorize(AuthorizeCollection),
}

/// Collection admission input, independent of any dunning workflow.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuthorizeCollection {
    /// Exact host binding to use.
    pub key: ConsentKey,
    /// Reference to the receivable being collected.
    pub obligation_ref: String,
    /// Business intent used by the execution and settlement systems.
    pub intent_ref: String,
    /// Stable execution operation identity.
    pub operation_ref: String,
    /// Requested maximum. Issuance is limited to the collectible balance.
    pub requested: Money,
    /// Consent purpose required for this request.
    pub purpose: ConsentPurpose,
}

/// Scoped semantic query of the original refund route.
pub struct ReadOriginalRefundRoute(pub PrefixedUlid);

/// Resolve the frozen saved-method binding by execution reservation for the host driver.
pub struct ReadCollectionBinding(pub PrefixedUlid);
