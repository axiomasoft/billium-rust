mod decimal;
mod pricing;
mod proration;
mod run;
pub(crate) mod tax;

pub use proration::{ProrationFraction, ProrationPolicy, RatingPeriod};
pub use run::*;

use billium_core::{CurrencyCode, DecimalId, Money, RoundingMode};
use serde::{Deserialize, Serialize};

pub use decimal::Decimal;

const ISO_REVISION: &str = "ISO4217-2026-10";

/// Identity of one immutable edition of an opaque commercial price reference.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PriceKey {
    /// Commercial price reference.
    pub price_ref: String,
    /// Exact edition requested.
    pub version: DecimalId,
}

/// Stable strategy identifiers from the rating source contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StrategyId {
    /// One amount per component occurrence.
    Fixed,
    /// A price multiplied by converted quantity.
    PerUnit,
    /// Each occupied tier prices its own portion.
    TieredGraduated,
    /// A single matching tier prices the whole quantity.
    TieredVolume,
}

/// Price terms carry the strategy identifier and its corresponding shape.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(
    tag = "strategyId",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PriceTerms {
    /// Fixed price per component occurrence.
    Fixed {
        /// Exact major-unit amount.
        amount: Decimal,
    },
    /// Quantity multiplied by a rate.
    PerUnit {
        /// Exact major-unit price per converted unit.
        unit_price: Decimal,
    },
    /// Add each tier's occupied portion and flat fee.
    TieredGraduated {
        /// Ordered, contiguous tiers starting at zero.
        tiers: Vec<Tier>,
    },
    /// Pick one tier using its inclusive lower bound.
    TieredVolume {
        /// Ordered, contiguous tiers starting at zero.
        tiers: Vec<Tier>,
    },
}

impl PriceTerms {
    /// Identifier used to resolve the exact registered strategy version.
    pub const fn strategy_id(&self) -> StrategyId {
        match self {
            Self::Fixed { .. } => StrategyId::Fixed,
            Self::PerUnit { .. } => StrategyId::PerUnit,
            Self::TieredGraduated { .. } => StrategyId::TieredGraduated,
            Self::TieredVolume { .. } => StrategyId::TieredVolume,
        }
    }
}

/// One tier. Its position in the ordered list is its index.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Tier {
    /// Inclusive lower bound for volume selection.
    pub lower: Decimal,
    /// Exclusive upper bound, absent on the last tier.
    pub upper: Option<Decimal>,
    /// Exact major-unit rate.
    pub unit_price: Decimal,
    /// Exact major-unit flat fee for an occupied tier.
    pub flat_fee: Decimal,
}

/// Adjustment applied after exact unit conversion.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IncrementMode {
    /// Preserve the converted quantity.
    None,
    /// Round toward the next billing increment.
    Ceil,
    /// Round toward the previous billing increment.
    Floor,
}

/// Explicit conversion and rounding rules for billable quantities.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuantityRules {
    /// Precision of the converted quantity.
    pub scale: u8,
    /// Numerator of the conversion.
    pub conversion_numerator: DecimalId,
    /// Denominator of the conversion.
    pub conversion_denominator: DecimalId,
    /// Positive billing increment.
    pub billing_increment: Decimal,
    /// Direction of increment rounding.
    pub increment_mode: IncrementMode,
}

/// Identity of a period-final commitment within the price's seller.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitmentScope {
    /// Billing account receiving the charge.
    pub billing_account_ref: String,
    /// Commercial component to which the bounds apply.
    pub component_ref: String,
    /// Billing period covered by the commitment.
    pub period_ref: String,
}

/// Period-final commitment consumed by amounts already billed on its frozen basis.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Commitment {
    /// Billing scope of the bound.
    pub scope: CommitmentScope,
    /// Optional minimum net money for the period.
    pub minimum: Option<Money>,
    /// Optional maximum net money for the period.
    pub maximum: Option<Money>,
}

/// Frozen already-billed evidence for the period-final calculation.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitmentBasis {
    /// Seller that supplied the frozen evidence.
    pub seller_ref: String,
    /// Billing scope of the evidence.
    pub scope: CommitmentScope,
    /// Already billed net money for that scope.
    pub already_billed_net: Money,
    /// Digest identifying the frozen evidence.
    pub basis_digest: String,
}

/// Immutable pricing inputs published for a seller and exact price edition.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PriceVersion {
    /// Seller authorized to publish the version.
    pub seller_ref: String,
    /// Commercial identity.
    pub key: PriceKey,
    /// Version under the terms' strategy identifier.
    pub strategy_version: u32,
    /// Settlement currency.
    pub currency: CurrencyCode,
    /// ISO 4217 minor-unit exponent selected by publication.
    pub currency_exponent: u8,
    /// Pinned revision of the currency catalog.
    pub exponent_version: String,
    /// Billable usage unit.
    pub unit: String,
    /// Exact quantity conversion and increment rules.
    pub quantity_rules: QuantityRules,
    /// Strategy-specific prices or tiers.
    pub terms: PriceTerms,
    /// Explicit monetary rounding rule.
    pub rounding_mode: RoundingMode,
    /// Revision of the monetary rounding policy.
    pub rounding_policy_version: String,
    /// Period-final bounds, if applicable.
    pub commitment: Option<Commitment>,
}

/// Inputs to the pricing calculation for a published edition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PricingInput {
    /// Metered quantity. Fixed occurrence pricing also accepts no quantity.
    pub quantity: Option<Decimal>,
    /// Frozen basis required when a commitment is configured.
    pub commitment_basis: Option<CommitmentBasis>,
}

/// Exact pricing outputs and the rounded standalone subtotal.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceQuote {
    /// Converted quantity after applying the selected increment.
    pub billable_quantity: Decimal,
    /// Exact major-unit amount from the strategy.
    pub raw_amount: Decimal,
    /// Exact major-unit amount after the optional commitment.
    pub priced_amount: Decimal,
    /// Standalone subtotal rounded in the publication's currency and mode.
    pub subtotal: Money,
}
