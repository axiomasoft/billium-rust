use crate::{PaymentIntent, WriterLease};
use billium_ports::PortFuture;

/// Trusted host verifies namespace ownership, origin, readiness, merchant qualification
/// and writer authority for this exact request. Called outside financial locks.
pub trait WriterAdmission<Scope>: Send + Sync {
    /// Resolve the scoped merchant credentials by reference and attest the writer lease.
    /// Returned evidence contains only the credential locator.
    fn verify<'a>(
        &'a self,
        scope: &'a Scope,
        namespace: &'a str,
        intent: &'a PaymentIntent,
    ) -> PortFuture<'a, WriterLease>;
}

/// Host adapter for a qualified merchant. Resolve credentials by their frozen
/// locator and verify provider evidence against the exact attempt before confirming.
pub trait PaymentDriver<Scope>: Send + Sync {
    /// Perform the specified action using the attempt reference as provider key.
    fn perform<'a>(
        &'a self,
        scope: &'a Scope,
        namespace: &'a str,
        attempt: &'a crate::PaymentAttempt,
    ) -> PortFuture<'a, crate::ProviderOutcome>;
    /// Look up the original effect without issuing a new financial operation.
    fn find<'a>(
        &'a self,
        scope: &'a Scope,
        namespace: &'a str,
        attempt: &'a crate::PaymentAttempt,
    ) -> PortFuture<'a, crate::ProviderOutcome>;
}

/// Host SPI for the original merchant's authenticated callback format.
pub trait CallbackVerifier<Scope>: Send + Sync {
    /// Resolve the archive within this scope, check its byte digest, verify the
    /// original provider signature and return only a successful immediate charge.
    /// Archive access and verification run outside the reducer transaction.
    fn verify_charge<'a>(
        &'a self,
        scope: &'a Scope,
        namespace: &'a str,
        merchant: &'a crate::MerchantRevision,
        evidence: &'a crate::ArchivedCallback,
    ) -> PortFuture<'a, crate::VerifiedCharge>;
}
