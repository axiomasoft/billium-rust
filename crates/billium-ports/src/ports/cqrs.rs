use std::{future::Future, pin::Pin};

use billium_core::ProblemDetails;

/// A pending command receipt or query result, independent of the runtime.
pub type PortFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, ProblemDetails>> + Send + 'a>>;

/// Dispatches typed billing commands under an authenticated scope.
pub trait CommandBus<C>: Send + Sync {
    /// Trusted tenant, seller and actor context supplied by admission.
    type Context;
    /// The receipt returned after commit or on an idempotent replay.
    type Receipt;

    /// Applies a command atomically under the caller's idempotency key.
    fn dispatch<'a>(
        &'a self,
        ctx: &'a Self::Context,
        idempotency_key: &'a str,
        command: C,
    ) -> PortFuture<'a, Self::Receipt>;
}

/// Executes typed, read-only projections under an authenticated scope.
pub trait SemanticQuery<Q>: Send + Sync {
    /// Trusted tenant, seller and actor context supplied by admission.
    type Context;
    /// The projection or page returned by this query.
    type Output;

    /// Reads the requested projection within the caller's scope.
    fn execute<'a>(&'a self, ctx: &'a Self::Context, query: Q) -> PortFuture<'a, Self::Output>;
}
