mod feed;

use crate::{AppliedCommand, BusinessRefusal, FinancialCommand, valid_reference};
use billium_core::ProblemCode;
pub use feed::*;
use std::future::Future;

/// Installed handler for one command kind. All writes use the borrowed root transaction.
pub trait FinancialOperation<Tx>: Send + Sync {
    /// Stable idempotency namespace, e.g. ledger.record.
    const KIND: &'static str;
    /// Installed module closure required for a new financial intent.
    const MODULES: &'static [&'static str];
    /// Admission class after replay. Refund handlers also verify original ownership,
    /// refund capacity and current rights in their transaction.
    const CLASS: crate::OperationClass = crate::OperationClass::NewIntent;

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

/// Apply a verified observation on the active custody transaction. Implementations
/// must limit effects to this transaction, including any publications.
pub trait CustodyHandler<Tx>: Send + Sync {
    /// Installed module closure, in addition to the platform module.
    const MODULES: &'static [&'static str];

    /// Apply or classify the delivery. Errors roll back the root.
    fn apply(
        &self,
        tx: &mut Tx,
        receipt_id: &billium_core::PrefixedUlid,
        observation: &crate::Observation,
        canonical_bytes: &str,
    ) -> impl Future<Output = Result<crate::InboxEffect, ProblemCode>> + Send;
}

/// Transport for a committed outbox claim. The host can sign the external envelope
/// and must preserve the stable publication identity on retries.
pub trait EventPublisher: Send + Sync {
    /// Return success only when the destination acknowledges custody.
    fn publish(
        &self,
        destination: &str,
        delivery: &crate::Delivery,
    ) -> impl Future<Output = Result<(), ProblemCode>> + Send;
}

mod module_lifecycle;
pub use module_lifecycle::{ModuleStatus, ModuleTransitionEvidence};
