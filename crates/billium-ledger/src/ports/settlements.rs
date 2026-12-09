use billium_core::Money;

/// Query a charge by its immutable executor binding.
pub struct ReadPaymentStatus {
    /// Source executor.
    pub source_authority: String,
    /// Original payment operation.
    pub operation_ref: String,
}

/// Read original business receipts for one observed operation.
pub struct AllocationByOperation(pub ReadPaymentStatus);

/// Evaluate a refund on the same snapshot used for payment status.
pub struct ReadRefundAuthorization {
    /// Bound charge.
    pub payment: ReadPaymentStatus,
    /// None evaluates refunding all normal capacity.
    pub requested: Option<Money>,
}

/// The collection owner's participant in a no-effect closure. Implementations lock the step,
/// verify its authorization, revision and evidence, and reject a committed permit or any
/// pending, unknown or sent effect. The lock is held by the ledger's financial root until commit.
pub trait NoEffectVerifier<Tx>: Send + Sync {
    /// Attest the exact requested proof while borrowing the active root transaction.
    fn verify<'a>(
        &'a self,
        tx: &'a mut Tx,
        root: &'a billium_core::PrefixedUlid,
        closure: &'a crate::CloseSettlementIntent,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(), billium_core::ProblemCode>> + Send + 'a>,
    >;
}
