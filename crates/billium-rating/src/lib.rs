//! Versioned commercial pricing rules and CQRS request types.
#![forbid(unsafe_code)]

mod application;
mod domain;
mod ports;

pub use application::StrategyRegistry;
pub use domain::{
    Commitment, CommitmentBasis, CommitmentScope, Decimal, IncrementMode, PriceKey, PriceQuote,
    PriceTerms, PriceVersion, PricingInput, QuantityRules, StrategyId, Tier,
};
pub use ports::{PublishPrice, QuotePrice, ReadPrice};

pub use application::{RatingEngine, rerate_usage};
pub use domain::{
    FrozenBasis, FrozenComponent, FrozenUsage, ProrationFraction, ProrationPolicy, RatedLine,
    RatedMoney, RatedResult, RatingComponent, RatingOccurrence, RatingPeriod, RatingRun,
    RoundingStage, TaxMode, TaxSnapshot, UsageRevision,
};
pub use ports::{BookRating, BookRatingInput, ReplayRating};
