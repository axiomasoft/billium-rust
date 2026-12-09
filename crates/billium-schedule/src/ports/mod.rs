use billium_core::{DecimalId, PrefixedUlid, UtcTimestamp};
use billium_ledger::DuePolicy;
use billium_rating::{CommitmentBasis, RoundingStage, TaxSnapshot, UsageRevision};
use serde::{Deserialize, Serialize};

use crate::{NoChargeApproval, ScheduleTerms};

/// Preview a proposed revision's calendar period.
pub struct QuotePeriod {
    /// Proposed commercial terms.
    pub terms: ScheduleTerms,
    /// Ordinal selected for the approval quote.
    pub ordinal: u32,
}

/// Publish a new immutable schedule revision under compare-and-set.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplyScheduleRevision {
    /// Schedule ULID.
    pub schedule_ref: PrefixedUlid,
    /// Expected prior revision, empty when first registering the component.
    pub expected_revision: Option<DecimalId>,
    /// Proposed commercial terms.
    pub terms: ScheduleTerms,
    /// Ordinal covered by the approved proposal.
    pub quote_ordinal: u32,
    /// Canonical digest returned by QuotePeriod.
    pub quote_digest: String,
}

/// Ensure and book one normal billing occurrence through the financial root.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnsureOccurrence {
    /// Schedule ULID.
    pub schedule_ref: PrefixedUlid,
    /// Applied revision pinned by the caller.
    pub schedule_revision: DecimalId,
    /// Zero-based calendar period.
    pub ordinal: u32,
    /// Original tax resolver output.
    pub tax: TaxSnapshot,
    /// Rounding order pinned by the agreement.
    pub rounding_stage: RoundingStage,
    /// Frozen quantity required for usage settlement.
    pub usage: Option<UsageRevision>,
    /// Frozen period commitment evidence where applicable.
    pub commitment_basis: Option<CommitmentBasis>,
    /// Frozen due and collection eligibility evidence.
    pub due_policy: Option<DuePolicy>,
    /// Host approval for an explicitly zero rated result.
    pub no_charge: Option<NoChargeApproval>,
}

/// Read an occurrence and append-only amendments by its business identity.
pub struct ReadOccurrence(pub String);

/// Trusted command coordinates alongside a typed, canonical input.
pub struct ScheduleCommand<C> {
    /// Command ULID assigned by the trusted caller.
    pub id: PrefixedUlid,
    /// Observed instant used for publication.
    pub received_at: UtcTimestamp,
    /// Typed command body used for idempotency.
    pub input: C,
}

/// Apply late usage to an already booked period at the expected effective basis.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CorrectOccurrenceUsage {
    /// Parent occurrence business reference.
    pub occurrence_ref: String,
    /// Compare-and-set pin for the last effective rated basis.
    pub expected_basis_ref: PrefixedUlid,
    /// Replacement aggregate from the same series.
    pub usage: UsageRevision,
    /// Explicit credit release policy when the correction reduces an issued charge.
    pub credit_mode: Option<billium_ledger::CreditNoteMode>,
}

/// Read the append-only correction history of a booked occurrence.
pub struct ReadOccurrenceCorrections(pub String);

mod sponsored_slot;
pub use sponsored_slot::*;
