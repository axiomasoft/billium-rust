//! Commercial calendars, immutable period quotes and billing occurrence commands.
#![forbid(unsafe_code)]

mod application;
mod domain;
mod ports;

pub use application::{compare_revision, occurrence_ref, quote, validate_outcome};
pub use domain::{
    Amendment, AmendmentKind, Boundary, BoundaryKind, Calendar, Component, CorrectionOutcome,
    FoldPolicy, Frequency, GapPolicy, NoChargeApproval, NoChargeReason, Occurrence,
    OccurrenceCorrection, OccurrenceOutcome, PeriodQuote, Purpose, ScheduleTerms,
};
pub use ports::{
    ApplyScheduleRevision, CorrectOccurrenceUsage, EnsureOccurrence, QuotePeriod, ReadOccurrence,
    ReadOccurrenceCorrections, ScheduleCommand,
};
pub use ports::{
    BookSponsoredSlot, ReadCommercialCapabilities, ReadSponsoredSlot, SponsoredSlotBooking,
};
