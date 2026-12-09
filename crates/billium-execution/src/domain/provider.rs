use crate::Reservation;
use billium_core::{Money, PrefixedUlid, ProblemCode};
use serde::{Deserialize, Serialize};

/// Provider action within an admitted root reservation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentAction {
    /// Immediate charge.
    Execute,
    /// Establish an authorized limit.
    Authorize,
    /// Consume confirmed authorization.
    Capture,
    /// Release uncaptured authorization.
    Void,
    /// Return confirmed captured funds.
    Refund,
    /// Cancel an unsent root.
    Cancel,
}

/// Stable business identity and requested amount.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderOperation {
    /// Reservation assigned by writer admission.
    pub reservation_ref: PrefixedUlid,
    /// Root or child operation identity.
    pub operation_ref: String,
    /// Action to perform.
    pub action: PaymentAction,
    /// Amount in the original currency.
    pub money: Money,
}

/// Frozen identity supplied to both transport and recovery.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaymentAttempt {
    /// Provider idempotency identity.
    pub attempt_ref: PrefixedUlid,
    /// Original account, route and credential locator.
    pub reservation: Reservation,
    /// Requested effect.
    pub operation: ProviderOperation,
}

/// Definitive result for the exact attempt and amount. Indeterminate transport
/// or lookup outcomes remain pending and are returned as port errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderOutcome {
    /// Exact requested amount confirmed.
    Confirmed,
    /// Definitive evidence of no effect.
    Declined,
}

/// Available amounts after confirmed effects and outstanding holds.
#[derive(Default)]
pub struct ProviderCapacity {
    /// Confirmed authorization less pending/confirmed captures and voids.
    pub capturable: i64,
    /// Confirmed captures less pending/confirmed refunds.
    pub refundable: i64,
}

impl ProviderOperation {
    /// Validate against the locked root and retained capacity.
    pub fn validate(
        &self,
        root: &Reservation,
        capacity: ProviderCapacity,
    ) -> Result<(), ProblemCode> {
        if self.money.currency != root.intent.money.currency {
            return Err(ProblemCode::MoneyCurrencyMismatch);
        }
        if self.money.minor <= 0 || !billium_platform::valid_reference(&self.operation_ref) {
            return Err(ProblemCode::ValidationInvalid);
        }
        let is_root = matches!(
            self.action,
            PaymentAction::Execute | PaymentAction::Authorize | PaymentAction::Cancel
        );
        if is_root != (self.operation_ref == root.intent.operation_ref)
            || (is_root && self.money != root.intent.money)
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        match self.action {
            PaymentAction::Capture | PaymentAction::Void
                if self.money.minor > capacity.capturable =>
            {
                Err(ProblemCode::CaptureCapacityExceeded)
            }
            PaymentAction::Refund if self.money.minor > capacity.refundable => {
                Err(ProblemCode::RefundCapacityExceeded)
            }
            _ => Ok(()),
        }
    }
}
