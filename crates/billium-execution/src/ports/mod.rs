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
