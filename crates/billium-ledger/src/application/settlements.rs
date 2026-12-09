use billium_core::{CurrencyCode, Money, decimal_i64};
use serde::{Deserialize, Serialize};

/// Freeze the ordered obligations eligible for funds observed under a business intent.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeclareSettlementIntent {
    /// Seller's billing account.
    pub billing_account_ref: String,
    /// Authenticated observation's business intent.
    pub business_intent_ref: String,
    /// Settlement currency.
    pub currency: CurrencyCode,
    /// In policy tie-break order.
    pub obligation_refs: Vec<String>,
    /// Source allocation policy (pro_rata_open/1).
    pub policy_version: String,
}

/// Disposition attested under the owner's step lock.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoEffectKind {
    /// Step was never admitted.
    NotAdmitted,
    /// Step was never dispatched.
    NotDispatched,
}

/// Immutable closure evidence. The owner additionally attests this exact input to the financial root.
#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloseSettlementIntent {
    /// Account containing the intent.
    pub billing_account_ref: String,
    /// Intent identity bound to the step.
    pub business_intent_ref: String,
    /// Expected intent currency.
    pub currency: CurrencyCode,
    /// Revision seen under the owner's lock.
    pub expected_revision: i32,
    /// Closure business identity.
    pub closure_ref: String,
    /// Authorization of the collection step.
    pub step_authorization_ref: String,
    /// Recorded decision.
    pub proof_kind: NoEffectKind,
    /// Owner's durable no-effect evidence.
    pub evidence_ref: String,
    /// Reason for closure.
    pub cause: String,
}

/// Exactly one source of funds.
#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AllocationSource {
    /// Applied, source-qualified charge.
    Payment {
        /// Original executor.
        source_authority: String,
        /// Original charge.
        operation_ref: String,
    },
    /// Credit issued for this account.
    CustomerCredit {
        /// Immutable customer credit identity.
        credit_ref: String,
    },
}

/// Apply an exact amount to one obligation.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Allocate {
    /// Billing account shared by source and target.
    pub billing_account_ref: String,
    /// Identity of this placement.
    pub allocation_ref: String,
    /// Target obligation.
    pub obligation_ref: String,
    /// Positive minor units.
    pub money: Money,
    /// Payment or prepaid credit.
    pub source: AllocationSource,
    /// Placement reason.
    pub cause: String,
}

/// Reverse a whole placement and optionally place a smaller amount back on the same pair.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReverseAllocation {
    /// Original billing account.
    pub billing_account_ref: String,
    /// Identity of the correction.
    pub reversal_ref: String,
    /// Journal reference, including a previous reversal's remainder.
    pub original_entry_ref: String,
    /// Optional amount to place again.
    pub remainder: Option<Money>,
    /// Reason retained with the original identity.
    pub cause: String,
}

/// How to treat the debt reopened by a confirmed refund.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReallocationMode {
    /// Leave it open.
    Reversal,
    /// Issue credit for the released amount.
    CreditNote,
}

/// Release excess allocations last-in first-out for one confirmed refund basis.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReallocatePayment {
    /// Original executor.
    pub source_authority: String,
    /// Charge identity.
    pub payment_ref: String,
    /// Expected cumulative refund. A later refund is a different business operation.
    #[serde(with = "decimal_i64")]
    pub refunded_minor: i64,
    /// Approved release policy (refund/1).
    pub policy_version: String,
    /// Disposition of reopened receivables.
    pub mode: ReallocationMode,
}

impl ReallocatePayment {
    /// Source-qualified refund identity from Billium's PaymentSource::identity.
    pub fn receipt_ref(&self) -> String {
        use percent_encoding::utf8_percent_encode;
        use sha2::{Digest, Sha256};
        let encode = crate::domain::REFERENCE_ESCAPE;
        let key = format!(
            "payment:{}:{}@{}",
            utf8_percent_encode(&self.source_authority, encode),
            utf8_percent_encode(&self.payment_ref, encode),
            self.refunded_minor
        );
        if "reallocation:".len() + key.len() + "#2147483647".len() > 200 {
            format!("reallocation:sha256:{:x}", Sha256::digest(key))
        } else {
            format!("reallocation:{key}")
        }
    }
}
