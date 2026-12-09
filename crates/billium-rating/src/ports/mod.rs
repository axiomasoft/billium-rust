use billium_core::{PrefixedUlid, UtcTimestamp};

use crate::{PriceKey, PriceVersion, PricingInput};

/// Publish an immutable price through CommandBus.
pub struct PublishPrice {
    /// Candidate command receipt ID supplied by the host.
    pub id: PrefixedUlid,
    /// Timestamp supplied by the host for first publication.
    pub received_at: UtcTimestamp,
    /// Exact edition and executable terms.
    pub price: PriceVersion,
}

/// Retrieve one published price edition through SemanticQuery.
pub struct ReadPrice {
    /// Exact price identity and edition.
    pub key: PriceKey,
}

/// Calculate a quote from a published price edition through SemanticQuery.
pub struct QuotePrice {
    /// Exact price identity and edition.
    pub key: PriceKey,
    /// Billable input and optional frozen commitment evidence.
    pub input: PricingInput,
}

/// Freeze and book one occurrence through the rating CommandBus.
pub struct BookRating {
    /// Candidate command receipt ID supplied by the host.
    pub id: PrefixedUlid,
    /// Timestamp supplied by the host for booking publication.
    pub received_at: UtcTimestamp,
    /// Original occurrence and exact source revisions.
    pub input: BookRatingInput,
}

/// Input to the rating booking command.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BookRatingInput {
    /// Source occurrence identity, period and evidence.
    pub occurrence: crate::RatingOccurrence,
    /// Exact price and tax inputs for each rated component.
    pub components: Vec<crate::RatingComponent>,
}

/// Read a run and recalculate its result from the frozen basis.
pub struct ReplayRating {
    /// Identity returned by booking.
    pub run_ref: PrefixedUlid,
}
