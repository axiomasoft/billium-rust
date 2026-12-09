use billium_core::{DecimalId, Money, PrefixedUlid, UtcTimestamp};
use billium_rating::{PriceKey, RatingPeriod};
use serde::{Deserialize, Serialize};

use super::{Boundary, Calendar};

/// Billable normal occurrence purposes from the schedule donor.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// Recurring charge for a calendar interval.
    RecurringCharge,
    /// Charge for a frozen metered usage interval.
    UsageSettlement,
}

impl Purpose {
    /// Stable schedule identity value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RecurringCharge => "recurring_charge",
            Self::UsageSettlement => "usage_settlement",
        }
    }
}

/// Stable commercial references and the published pricing revision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Component {
    /// Commercial charge component.
    pub component_ref: String,
    /// Agreement owning the component.
    pub agreement_ref: String,
    /// Debtor covered by the agreement.
    pub customer_ref: String,
    /// Account to which the obligation belongs.
    pub billing_account_ref: String,
    /// Immutable published price.
    pub price: PriceKey,
}

/// Immutable terms selected by a schedule revision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleTerms {
    /// The agreement component and its pricing pin.
    pub component: Component,
    /// Business purpose.
    pub purpose: Purpose,
    /// The calendar rules used to resolve intervals.
    pub calendar: Calendar,
}

/// Resolved interval offered for approval and subsequently frozen.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PeriodQuote {
    /// Original zero-based ordinal from the anchor.
    pub ordinal: u32,
    /// Half-open UTC service period.
    pub service_period: RatingPeriod,
    /// Local start and UTC-resolution evidence.
    pub start_boundary: Boundary,
    /// Local end and UTC-resolution evidence.
    pub end_boundary: Boundary,
    /// Cutoff before the start.
    pub cutoff_at: UtcTimestamp,
    /// Canonical digest of the covered terms and resolved evidence.
    pub digest: String,
}

/// Reason for an explicitly approved zero rated amount.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoChargeReason {
    /// A zero tariff was approved.
    ApprovedZeroPrice,
    /// Zero metered quantity was approved.
    ApprovedZeroQuantity,
}

/// Host approval pinned before emitting a no-charge receipt.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoChargeApproval {
    /// Approved zero-result reason.
    pub reason: NoChargeReason,
    /// Host evidence reference.
    pub approval_ref: String,
    /// Canonical digest of the host evidence.
    pub approval_digest: String,
}

/// Linked state of the immutable economic operation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum OccurrenceOutcome {
    /// A nonzero receivable was issued from the rating basis.
    Obligated {
        /// Receivable identity.
        obligation_ref: PrefixedUlid,
    },
    /// A zero rating was booked with an explicit approval.
    NoCharge {
        /// Canonical no-charge receipt digest.
        digest: String,
    },
}

/// Original booking and interval returned on business replay.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Occurrence {
    /// Internal occurrence PK.
    pub id: PrefixedUlid,
    /// Stable PHP business identity.
    pub occurrence_ref: String,
    /// Original schedule identity.
    pub schedule_ref: PrefixedUlid,
    /// Original applied revision.
    pub schedule_revision: DecimalId,
    /// Original frozen period.
    pub period: PeriodQuote,
    /// Period identity selected by the rating basis.
    pub period_ref: String,
    /// Frozen rating basis.
    pub rated_basis_ref: PrefixedUlid,
    /// Exact booked gross minor units.
    pub gross: Money,
    /// Original financial outcome.
    pub outcome: OccurrenceOutcome,
}

/// How a new schedule revision relates to an already booked period.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AmendmentKind {
    /// The proposed revision preserves the prior commercial basis.
    RevisionConfirmed,
    /// A separate correction is required for a changed proposal.
    AmendmentRequired,
}

/// Immutable decision recorded alongside an applied revision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Amendment {
    /// Applied revision that prompted this decision.
    pub schedule_revision: DecimalId,
    /// Effect on the original occurrence.
    pub kind: AmendmentKind,
}

/// Ledger effect of the corrected rating relative to the preceding effective basis.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum CorrectionOutcome {
    /// Additional debt for the positive delta.
    Obligation {
        /// New obligation reference.
        obligation_ref: PrefixedUlid,
    },
    /// Credit against an issued invoice.
    CreditNote {
        /// Issued credit note reference.
        credit_note_ref: String,
    },
    /// Updated source evidence with no monetary movement.
    None,
}

/// Booked child revision of an occurrence, with its original service period.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OccurrenceCorrection {
    /// Stable correction identity derived from the parent and revision.
    pub correction_ref: String,
    /// Parent occurrence business reference.
    pub occurrence_ref: String,
    /// Monotonic child revision starting at one.
    pub correction_revision: DecimalId,
    /// Original booking before any correction.
    pub original_basis_ref: PrefixedUlid,
    /// Former effective basis used for the delta.
    pub predecessor_basis_ref: PrefixedUlid,
    /// New effective basis.
    pub corrected_basis_ref: PrefixedUlid,
    /// The exact original service period.
    pub service_period: billium_rating::RatingPeriod,
    /// Digest of the replacement aggregate.
    pub source_digest: String,
    /// Canonical digest of the corrected calculation.
    pub rated_digest: String,
    /// Signed net, tax and gross change in each currency-tagged minor amount.
    pub delta: billium_rating::RatedMoney,
    /// Resulting ledger operation.
    pub outcome: CorrectionOutcome,
}
