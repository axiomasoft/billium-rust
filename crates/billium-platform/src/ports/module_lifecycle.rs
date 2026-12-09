use billium_core::{DecimalId, ProblemCode};
use std::future::Future;

use crate::{ModuleState, TransitionFacts};

/// Installed state supplied with the owner's evidence request.
#[derive(Clone, Copy, Debug)]
pub struct ModuleStatus {
    /// Lifecycle state at the transaction's snapshot.
    pub state: ModuleState,
    /// Compare-and-set generation.
    pub generation: DecimalId,
}

/// Resolve complete owning-module facts on the caller's scoped transaction.
/// The write path holds the admission barrier before calling this port.
pub trait ModuleTransitionEvidence<Tx>: Send + Sync {
    /// Return None if ownership, freshness, or completeness cannot be established.
    /// Keep network and external effects outside this transaction.
    fn read(
        &self,
        tx: &mut Tx,
        module: &str,
        current: ModuleStatus,
        evidence_ref: Option<&str>,
    ) -> impl Future<Output = Result<Option<TransitionFacts>, ProblemCode>> + Send;
}
