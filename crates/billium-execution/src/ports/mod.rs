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
    /// Check the installed revision and action before recording new provider work.
    fn supports(&self, _: &crate::MerchantRevision, _: crate::PaymentAction) -> bool {
        true
    }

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

/// Trusted reader of immutable provider reports. This port cannot initiate payments.
pub trait ProviderAbsenceVerifier<Scope>: Send + Sync {
    /// Authenticate this archived page, cursor, original provider reference, lookup
    /// namespace and full merchant binding. Return a certificate only after independent
    /// verification of provider absence capability and irreversible egress retirement
    /// for the entire supplied window (including any committed replay grant).
    fn verify_page<'a>(
        &'a self,
        scope: &'a Scope,
        namespace: &'a str,
        original: &'a crate::ReconciliationState,
        archive_ref: &'a str,
    ) -> PortFuture<'a, crate::ReconciliationPage>;
}

/// Independent host custodian of the exact first-egress bytes and provider retention window.
pub trait OriginalReplayAuthority<Scope>: Send + Sync {
    /// Verify operator approval, historical idempotency support, original request
    /// identity and current writer. Bound expiry by provider retention and credentials.
    fn authorize<'a>(
        &'a self,
        scope: &'a Scope,
        namespace: &'a str,
        original: &'a crate::ReconciliationState,
        approval_ref: &'a str,
        writer: &'a WriterLease,
    ) -> PortFuture<'a, crate::ReplayAuthorization>;
    /// Consume the committed grant once, rechecking expiry and writer fencing at
    /// egress. Send only the archived bytes and original provider idempotency key.
    fn invoke<'a>(
        &'a self,
        scope: &'a Scope,
        namespace: &'a str,
        grant: &'a crate::ReplayAuthorization,
    ) -> PortFuture<'a, ()>;
}

mod fiscal;
pub use fiscal::*;
