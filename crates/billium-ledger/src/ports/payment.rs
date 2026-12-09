use billium_core::Money;

/// Select an applied charge in the authenticated seller's ledger.
pub struct ReadAppliedPayment {
    /// Source executor bound to the external reference.
    pub source_authority: String,
    /// External operation reference.
    pub operation_ref: String,
}

/// Last consistent charge revision. Refund details never add to these totals.
#[derive(Debug)]
pub struct AppliedPayment {
    /// Source operation revision.
    pub revision: i64,
    /// Source operation state.
    pub state: String,
    /// Requested amount.
    pub requested: Money,
    /// Cumulative authorization.
    pub authorized: Money,
    /// Cumulative capture.
    pub captured: Money,
    /// Cumulative charge refund basis.
    pub refunded: Money,
    /// Whether later economic changes are on hold.
    pub held: bool,
}
