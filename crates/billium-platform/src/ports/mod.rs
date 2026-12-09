use crate::{AppliedCommand, BusinessRefusal, FinancialCommand, valid_reference};
use billium_core::ProblemCode;
use std::future::Future;

/// Installed handler for one command kind. All writes use the borrowed root transaction.
pub trait FinancialOperation<Tx>: Send + Sync {
    /// Stable idempotency namespace, e.g. ledger.record.
    const KIND: &'static str;
    /// Installed module closure required for a new financial intent.
    const MODULES: &'static [&'static str];

    /// Apply domain state inside the runner's savepoint. No external effects.
    fn apply(
        &self,
        tx: &mut Tx,
        command: &FinancialCommand,
    ) -> impl Future<Output = Result<AppliedCommand, BusinessRefusal>> + Send;

    /// Project any facts of the accepted transition before the root commit.
    fn project(
        &self,
        tx: &mut Tx,
        command: &FinancialCommand,
        applied: &AppliedCommand,
    ) -> impl Future<Output = Result<(), ProblemCode>> + Send;
}

/// An opaque lookup within an authenticated financial scope.
pub struct OpaqueReceipt {
    /// Original receipt class.
    class: String,
    /// Original body's receiptRef.
    reference: String,
}

impl OpaqueReceipt {
    /// Validate the two opaque lookup components.
    pub fn new(class: &str, reference: &str) -> Result<Self, ProblemCode> {
        if !valid_reference(class) || !valid_reference(reference) {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(Self {
            class: class.into(),
            reference: reference.into(),
        })
    }

    /// The validated class and reference supported by the lookup index.
    pub fn parts(&self) -> (&str, &str) {
        (&self.class, &self.reference)
    }
}

/// Capabilities of an admitted root used by the application pipeline.
pub trait FinancialTransaction: Send {
    /// Isolate the body so a durable refusal can discard its partial domain writes.
    fn begin_body(&mut self) -> impl Future<Output = Result<(), ProblemCode>> + Send;
    /// Return to the body savepoint, retaining only admission and the claim.
    fn discard_body(&mut self) -> impl Future<Output = Result<(), ProblemCode>> + Send;
    /// Append the accepted operation's event within the same root transaction.
    fn append_event(
        &mut self,
        receipt: &billium_core::PrefixedUlid,
        event: &crate::OutboxEvent,
    ) -> impl Future<Output = Result<(), ProblemCode>> + Send;
}
