mod notification;
pub use notification::*;

use crate::{ConsentFence, ConsentKey};
use billium_core::ProblemCode;
use billium_ports::PortFuture;

/// Fresh host authority, obtained outside billing transactions.
pub struct HostConsentAuthority {
    /// Host-attested identity in the requested seller/environment.
    pub key: ConsentKey,
    /// Host ordering checked against the persisted guard.
    pub fence: ConsentFence,
    /// Whether the host still authorizes debit.
    pub active: bool,
}

impl HostConsentAuthority {
    /// Reject inactive, stale, differently scoped, or cancelled authority.
    pub fn verify(&self, key: &ConsentKey, fence: ConsentFence) -> Result<(), ProblemCode> {
        if !self.active
            || &self.key != key
            || self.fence.source_revision < fence.source_revision
            || self.fence.cancellation_generation != fence.cancellation_generation
        {
            return Err(ProblemCode::OperationFinancialHold);
        }
        Ok(())
    }
}

/// Trusted host consent authority for the authenticated seller and environment.
pub trait CollectionConsentGuard<Scope>: Send + Sync {
    /// Get fresh authority for this exact consent. Fail closed if unavailable.
    fn current_authority<'a>(
        &'a self,
        scope: &'a Scope,
        key: &'a ConsentKey,
    ) -> PortFuture<'a, HostConsentAuthority>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use billium_core::DecimalId;

    #[test]
    fn active_host_evidence_cannot_cross_the_cancellation_fence() -> Result<(), &'static str> {
        let key = ConsentKey {
            consent_ref: "consent-1".into(),
            billing_account_ref: "account-1".into(),
            consent_version: DecimalId::new(1)?,
        };
        let fence = ConsentFence {
            source_revision: 10,
            cancellation_generation: 1,
        };
        let snapshot = HostConsentAuthority {
            key: key.clone(),
            fence,
            active: true,
        };
        assert_eq!(snapshot.verify(&key, fence), Ok(()));
        assert_eq!(
            snapshot.verify(
                &key,
                ConsentFence {
                    cancellation_generation: 2,
                    ..fence
                }
            ),
            Err(ProblemCode::OperationFinancialHold),
        );
        Ok(())
    }
}
