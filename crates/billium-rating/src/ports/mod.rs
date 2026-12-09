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
