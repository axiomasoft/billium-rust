use crate::{FiscalIntent, FiscalOutcome, FiscalRoute};
use billium_ports::PortFuture;

/// Trusted host SPI. Implementations resolve the exact frozen contract and
/// bind every verified response to the selected external ID and merchant.
pub trait FiscalDriver<Scope>: Send + Sync {
    /// Check exact version, route and correction support without egress.
    fn supports(&self, route: &FiscalRoute, correction: bool) -> bool;

    /// Register using the frozen external ID as the provider idempotency key.
    fn register_receipt<'a>(
        &'a self,
        scope: &'a Scope,
        intent: &'a FiscalIntent,
    ) -> PortFuture<'a, FiscalOutcome>;

    /// Find a receipt using the original external ID. This method never registers.
    fn find_receipt<'a>(
        &'a self,
        scope: &'a Scope,
        intent: &'a FiscalIntent,
    ) -> PortFuture<'a, FiscalOutcome>;

    /// Verify a callback against the frozen intent using scoped archived bytes.
    fn verify_callback<'a>(
        &'a self,
        scope: &'a Scope,
        intent: &'a FiscalIntent,
        archive_ref: &'a str,
    ) -> PortFuture<'a, FiscalOutcome>;
}
