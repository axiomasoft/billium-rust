use billium_core::{DecimalId, ProblemCode};
use serde::{Deserialize, Serialize};

use super::valid_reference;

/// An executor and its monotonic routing epoch.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecutionRoute {
    /// Opaque host executor identity.
    pub executor_ref: String,
    /// Routing barrier generation.
    pub routing_epoch: DecimalId,
}

impl ExecutionRoute {
    /// Validate the executor before storing the route.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        if !valid_reference(&self.executor_ref) {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }

    /// Check that the barrier advances by exactly one epoch.
    pub fn follows(&self, previous: &Self) -> bool {
        previous.routing_epoch.get().checked_add(1) == Some(self.routing_epoch.get())
    }
}

/// Immutable binding that must commit before dispatch. Lookups return the
/// complete binding even after the active executor changes.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IntentBinding {
    /// Caller context of the business intent.
    pub source_context: String,
    /// Identity of the business intent in that context.
    pub business_intent_ref: String,
    /// Identity used for downstream lookup.
    pub operation_ref: String,
    /// Frozen route.
    pub route: ExecutionRoute,
    /// Frozen merchant account.
    pub merchant_account_ref: String,
    /// Frozen merchant binding revision.
    pub binding_revision: String,
    /// Stable key presented to the original executor.
    pub command_key: String,
    /// Digest of the original request's canonical payload.
    pub payload_digest: String,
    /// A refund names the original charge's operation.
    pub original_charge_ref: Option<String>,
}

impl IntentBinding {
    /// Reject malformed routing identities and digests before reservation.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        self.route.validate()?;
        let refs = [
            self.source_context.as_str(),
            &self.business_intent_ref,
            &self.operation_ref,
            &self.merchant_account_ref,
            &self.binding_revision,
            &self.command_key,
        ];
        let digest_valid = self
            .payload_digest
            .strip_prefix("sha256:")
            .is_some_and(|digest| {
                digest.len() == 64
                    && digest
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            });
        if !refs.into_iter().all(valid_reference)
            || !digest_valid
            || self
                .original_charge_ref
                .as_deref()
                .is_some_and(|original| !valid_reference(original))
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }

    /// Refunds keep the charge's executor, account, revision and epoch.
    pub fn refunds(&self, original: &Self) -> bool {
        self.original_charge_ref.as_deref() == Some(&original.operation_ref)
            && original.original_charge_ref.is_none()
            && self.route == original.route
            && self.merchant_account_ref == original.merchant_account_ref
            && self.binding_revision == original.binding_revision
    }
}
