use billium_core::{DecimalId, PrefixedUlid};
use serde::{Deserialize, Serialize};

use crate::{EnsureOccurrence, Occurrence};

/// Book a partner-funded base and customer-funded token overage for one slot period.
/// The two published schedule revisions pin the respective payers and prices.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BookSponsoredSlot {
    /// Stable host slot assignment identity across commercial revisions.
    pub assignment_ref: String,
    /// Host assignment revision authorizing these terms.
    pub assignment_revision: DecimalId,
    /// Normalized net-billable stream authorized for the assignment.
    pub commercial_basis_ref: String,
    /// Versioned normalization of included and billable usage.
    pub normalization_ref: String,
    /// Recurring base charge to the sponsor.
    pub base: EnsureOccurrence,
    /// Customer usage settlement with a pinned token aggregate.
    pub overage: EnsureOccurrence,
}

/// The immutable pair of booked occurrences and their separate obligations.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SponsoredSlotBooking {
    /// Booking identity.
    pub id: PrefixedUlid,
    /// Host slot assignment.
    pub assignment_ref: String,
    /// Host terms authorized at booking.
    pub assignment_revision: DecimalId,
    /// Booked sponsor charge.
    pub base: Occurrence,
    /// Booked customer overage.
    pub overage: Occurrence,
}

/// Read a sponsored booking by its stable booking identity.
pub struct ReadSponsoredSlot(pub PrefixedUlid);

/// Read capabilities for the commercial composition in the current installation.
pub struct ReadCommercialCapabilities;
