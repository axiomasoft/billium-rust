use serde::{Deserialize, Serialize};
use std::fmt;

/// Whether the failed operation is recorded in a legacy command receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReceiptPolicy {
    /// No receipt is stored for this refusal.
    None,
    /// The refusal is stored for replay.
    Stored,
}

/// Legacy HTTP and receipt semantics for one Billium problem code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProblemPolicy {
    /// HTTP status from the Billium server contract.
    pub status: u16,
    /// Stable machine-readable category.
    pub category: &'static str,
    /// Whether a retry can succeed.
    pub retryable: bool,
    /// Whether the original command key can be reused.
    pub same_key: bool,
    /// Receipt persistence policy.
    pub receipt: ReceiptPolicy,
}

// Each row binds the PHP/Dart code to the server's x-billium-problem-http status.
macro_rules! problem_codes {
    ($($name:ident => ($wire:literal, $status:literal, $category:literal, $retry:literal, $key:literal, $receipt:ident)),+ $(,)?) => {
        /// Closed catalog for Billium spec revision 2027-01.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum ProblemCode {
            $(#[doc = $wire] #[serde(rename = $wire)] $name),+
        }

        impl ProblemCode {
            /// Registered wire identifier.
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$name => $wire),+ }
            }

            /// Routing and client retry semantics.
            pub const fn policy(self) -> ProblemPolicy {
                match self {
                    $(Self::$name => ProblemPolicy {
                        status: $status, category: $category, retryable: $retry,
                        same_key: $key, receipt: ReceiptPolicy::$receipt,
                    }),+
                }
            }
        }
    };
}

problem_codes! {
    ValidationInvalid => ("billium.validation.invalid", 400, "validation", false, true, None),
    SchemaUnsupported => ("billium.schema.unsupported", 400, "schema", false, true, None),
    MoneyScaleInvalid => ("billium.money.scale_invalid", 400, "money", false, true, None),
    MoneyCurrencyMismatch => ("billium.money.currency_mismatch", 400, "money", false, true, None),
    AuthDenied => ("billium.auth.denied", 403, "auth", false, true, None),
    IdempotencyConflict => ("billium.idempotency.conflict", 409, "idempotency", false, false, None),
    IdempotencyInFlight => ("billium.idempotency.in_flight", 503, "idempotency", true, true, None),
    KeyExpired => ("billium.key.expired", 410, "key", false, false, None),
    RecoveryRequired => ("billium.recovery.required", 423, "recovery", false, true, None),
    LookupUnavailable => ("billium.lookup.unavailable", 503, "lookup", true, true, None),
    RefundCapacityExceeded => ("billium.refund.capacity_exceeded", 409, "refund", false, false, Stored),
    OperationNotCancellable => ("billium.operation.not_cancellable", 409, "operation", false, false, Stored),
    ObservationParked => ("billium.observation.parked", 409, "observation", true, true, None),
    ObservationConflict => ("billium.observation.conflict", 409, "observation", false, false, Stored),
    UsageConflict => ("billium.usage.conflict", 409, "usage", false, false, None),
    PolicyUnknown => ("billium.policy.unknown", 409, "policy", false, false, Stored),
    InvoiceFrozen => ("billium.invoice.frozen", 409, "invoice", false, false, Stored),
    AllocationReallocationRequired => ("billium.allocation.reallocation_required", 409, "allocation", false, false, Stored),
    InstallationQuarantined => ("billium.installation.quarantined", 423, "installation", false, true, None),
    TransportUnavailable => ("billium.transport.unavailable", 503, "transport", true, true, None),
    AllocationExceedsOpen => ("billium.allocation.exceeds_open", 409, "allocation", false, false, Stored),
    AllocationExceedsAvailable => ("billium.allocation.exceeds_available", 409, "allocation", false, false, Stored),
    InvoiceTransitionInvalid => ("billium.invoice.transition_invalid", 409, "invoice", false, false, Stored),
    ReferenceUnknown => ("billium.reference.unknown", 409, "reference", true, true, None),
    CapabilityUnsupported => ("billium.capability.unsupported", 409, "capability", false, true, None),
    CaptureCapacityExceeded => ("billium.capture.capacity_exceeded", 409, "capture", false, false, Stored),
    AuthorizationCapacityExceeded => ("billium.authorization.capacity_exceeded", 409, "authorization", false, false, Stored),
    OperationFinancialHold => ("billium.operation.financial_hold", 409, "operation", false, false, Stored),
    LookupAmbiguous => ("billium.lookup.ambiguous", 409, "lookup", false, true, None),
    ModuleUnavailable => ("billium.module.unavailable", 409, "module", false, true, None),
    AuthUnauthenticated => ("billium.auth.unauthenticated", 401, "auth", false, true, None),
}

impl fmt::Display for ProblemCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::error::Error for ProblemCode {}
