mod correction;
pub use correction::rerate_usage;

mod run;
pub use run::RatingEngine;

use billium_core::ProblemCode;

use crate::{Decimal, PriceQuote, PriceVersion, PricingInput, StrategyId};

/// Registry of supported immutable strategy revisions.
pub struct StrategyRegistry;

impl StrategyRegistry {
    /// Strategy revisions that this runtime can execute.
    pub const CAPABILITIES: &[(StrategyId, u32)] = &[
        (StrategyId::Fixed, 1),
        (StrategyId::PerUnit, 1),
        (StrategyId::PerUnit, 2),
        (StrategyId::TieredGraduated, 1),
        (StrategyId::TieredVolume, 1),
    ];

    /// Check publication metadata, strategy capability, and version-specific terms.
    pub fn validate(price: &PriceVersion) -> Result<(), ProblemCode> {
        let strategy = (price.terms.strategy_id(), price.strategy_version);
        if !Self::CAPABILITIES.contains(&strategy) {
            return Err(ProblemCode::PolicyUnknown);
        }
        price.validate_terms()?;
        price
            .quantity_rules
            .validate(strategy == (StrategyId::PerUnit, 2))
    }

    /// Quote the requested edition using its exact registered strategy version.
    pub fn quote(price: &PriceVersion, input: &PricingInput) -> Result<PriceQuote, ProblemCode> {
        Self::validate(price)?;
        let quantity = match input.quantity {
            Some(quantity) => price.quantity_rules.billable(quantity)?,
            None if price.terms.strategy_id() == StrategyId::Fixed => Decimal::ZERO,
            None => return Err(ProblemCode::ValidationInvalid),
        };
        let raw_amount = price.terms.raw(quantity)?;
        let priced_amount = match (&price.commitment, &input.commitment_basis) {
            (Some(commitment), Some(basis)) => commitment.apply(price, basis, raw_amount)?,
            (None, None) => raw_amount,
            _ => return Err(ProblemCode::ValidationInvalid),
        };
        Ok(PriceQuote {
            billable_quantity: quantity,
            raw_amount,
            priced_amount,
            subtotal: priced_amount.to_money(price.currency, price.rounding_mode)?,
        })
    }
}
