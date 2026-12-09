use crate::PaymentAction;
use billium_core::{Money, PrefixedUlid, ProblemCode};
use billium_platform::valid_reference;
use serde::{Deserialize, Serialize};

/// Cash operations eligible for fiscalization.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FiscalOperation {
    /// Immediate sale.
    Charge,
    /// Capture of an authorization.
    Capture,
    /// Refund of captured funds.
    Refund,
}

impl FiscalOperation {
    /// An authorization, void or cancellation carries no cash effect.
    pub fn from_payment(action: PaymentAction) -> Option<Self> {
        match action {
            PaymentAction::Execute => Some(Self::Charge),
            PaymentAction::Capture => Some(Self::Capture),
            PaymentAction::Refund => Some(Self::Refund),
            PaymentAction::Authorize | PaymentAction::Void | PaymentAction::Cancel => None,
        }
    }

    /// Map the cash direction to its original receipt kind.
    pub fn receipt_kind(self) -> FiscalReceiptKind {
        match self {
            Self::Charge | Self::Capture => FiscalReceiptKind::Sale,
            Self::Refund => FiscalReceiptKind::Refund,
        }
    }
}

/// Frozen check type, using the donor receipt literals.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FiscalReceiptKind {
    /// Incoming funds.
    Sale,
    /// Returned funds.
    Refund,
    /// Sale correction.
    CorrectionSale,
    /// Refund correction.
    CorrectionRefund,
}

impl FiscalReceiptKind {
    /// Retain the direction of the original cash effect.
    pub fn correction(self) -> Self {
        match self {
            Self::Sale | Self::CorrectionSale => Self::CorrectionSale,
            Self::Refund | Self::CorrectionRefund => Self::CorrectionRefund,
        }
    }
}

/// Mutually exclusive fiscal routes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "route", rename_all = "snake_case", deny_unknown_fields)]
pub enum FiscalRoute {
    /// This operation has no fiscal requirement.
    None,
    /// Receipts issued by an external owner are projected locally.
    ProjectionOnly,
    /// Use the selected fiscal provider.
    FiscalDriver(FiscalDriverBinding),
    /// Use the provider's PSP receipt interface.
    PspPassthrough(FiscalDriverBinding),
}

impl FiscalRoute {
    /// Driver identity, when the route owns dispatch.
    pub fn binding(&self) -> Option<&FiscalDriverBinding> {
        match self {
            Self::FiscalDriver(binding) | Self::PspPassthrough(binding) => Some(binding),
            Self::None | Self::ProjectionOnly => None,
        }
    }
}

/// Exact host SPI identity. Credentials are resolved by the host.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FiscalDriverBinding {
    /// Qualified host driver identifier.
    pub driver_id: String,
    /// Exact contract version.
    pub contract_version: String,
}

/// Immutable policy revision for one executor profile and cash operation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FiscalPolicy {
    /// Original executor profile.
    pub execution_profile: String,
    /// Cash operation covered.
    pub operation: FiscalOperation,
    /// Positive append-only policy version.
    pub version: u32,
    /// Required handling.
    pub route: FiscalRoute,
}

impl FiscalPolicy {
    /// Enforce ownership and validate the frozen driver selection.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        let embedded = match self.execution_profile.as_str() {
            "embedded-commerz" => true,
            "standalone-billium" | "remote-billium" => false,
            _ => return Err(ProblemCode::CapabilityUnsupported),
        };
        let valid = match &self.route {
            FiscalRoute::None => true,
            FiscalRoute::ProjectionOnly => embedded,
            route => route.binding().is_some_and(|binding| {
                !embedded
                    && valid_reference(&binding.driver_id)
                    && valid_reference(&binding.contract_version)
            }),
        };
        if !valid || self.version == 0 {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

/// Actual cash identity and amount reconstructed from committed execution evidence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FiscalActualEffect {
    /// Original payment attempt.
    pub attempt_ref: PrefixedUlid,
    /// Economic identity (the cash effect record or the exact confirmed attempt).
    pub economic_effect_ref: PrefixedUlid,
    /// Frozen original executor.
    pub execution_profile: String,
    /// Root payment identity.
    pub root_operation_ref: String,
    /// Cash operation identity.
    pub operation_ref: String,
    /// Cash operation.
    pub operation: FiscalOperation,
    /// Exact positive amount.
    pub money: Money,
    /// Original merchant revision.
    pub merchant_revision_ref: String,
    /// Original evidence.
    pub evidence_ref: PrefixedUlid,
}

/// Immutable intent sent to the fiscal SPI, including its provider idempotency key.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FiscalIntent {
    /// Internal ULID.
    pub id: PrefixedUlid,
    /// Deterministic donor-style public intent reference.
    pub intent_ref: String,
    /// Deterministic donor-style external idempotency key.
    pub external_id: String,
    /// Source cash effect.
    pub effect: FiscalActualEffect,
    /// Frozen policy.
    pub policy: FiscalPolicy,
    /// Receipt direction and correction type.
    pub receipt_kind: FiscalReceiptKind,
    /// Exact receipt amount.
    pub money: Money,
    /// Zero for original receipts.
    pub correction_revision: u32,
    /// Original registered intent for a correction.
    pub parent_ref: Option<PrefixedUlid>,
    /// Operator reason for a correction.
    pub correction_reason: Option<String>,
}

/// Provider result authenticated and bound to the exact intent by the driver.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum FiscalOutcome {
    /// Prepared for first submission.
    Prepared,
    /// Submission started. Lookup is permitted after the first lease.
    Submitted,
    /// The provider's final outcome is still unknown.
    Unknown,
    /// Provider confirmed fiscalization.
    Registered {
        /// Stable provider receipt identity.
        receipt_ref: String,
    },
    /// Provider definitively refused registration.
    RejectedTerminal,
}

impl FiscalOutcome {
    /// A final state is retained across late evidence.
    pub fn terminal(&self) -> bool {
        matches!(self, Self::Registered { .. } | Self::RejectedTerminal)
    }
}

/// Seller-scoped intent read model.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FiscalIntentView {
    /// Frozen input.
    pub intent: FiscalIntent,
    /// Latest outcome.
    pub outcome: FiscalOutcome,
}
