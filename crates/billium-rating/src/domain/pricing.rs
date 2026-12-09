use super::{
    Commitment, CommitmentBasis, Decimal, ISO_REVISION, IncrementMode, PriceTerms, PriceVersion,
    QuantityRules, Tier, decimal::power,
};
use billium_core::{CurrencyCode, Money, ProblemCode, RoundingMode, div_rounded};
use billium_platform::valid_reference;

impl QuantityRules {
    fn convert_units(&self, units: i128) -> Result<i128, ProblemCode> {
        let denominator = i128::from(self.conversion_denominator.get());
        let numerator = i128::from(self.conversion_numerator.get());
        let whole = (units / denominator)
            .checked_mul(numerator)
            .ok_or(ProblemCode::ValidationInvalid)?;
        // Both factors in the remainder product fit in positive i64.
        let remainder = (units % denominator) * numerator;
        if remainder % denominator != 0 {
            return Err(ProblemCode::ValidationInvalid);
        }
        whole
            .checked_add(remainder / denominator)
            .ok_or(ProblemCode::ValidationInvalid)
    }

    pub(crate) fn validate(&self, per_unit_v2: bool) -> Result<(), ProblemCode> {
        if self.scale > 12
            || self.billing_increment.scale > self.scale
            || self.billing_increment.units == 0
            || (self.increment_mode == IncrementMode::None
                && !self
                    .billing_increment
                    .compare(Decimal::scaled(1, 0))
                    .is_eq())
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        if per_unit_v2 {
            // BC-ENV-46: even a single source unit must convert exactly.
            self.convert_units(power(self.scale))?;
        }
        Ok(())
    }

    pub(crate) fn billable(&self, quantity: Decimal) -> Result<Decimal, ProblemCode> {
        let converted = self.convert_units(quantity.rescale(self.scale)?)?;
        let mode = match self.increment_mode {
            IncrementMode::None => return Ok(Decimal::scaled(converted, self.scale)),
            IncrementMode::Ceil => RoundingMode::Ceil,
            IncrementMode::Floor => RoundingMode::Floor,
        };
        let increment = self.billing_increment.rescale(self.scale)?;
        let units = div_rounded(converted, increment, mode)
            .ok()
            .and_then(|value| value.checked_mul(increment))
            .ok_or(ProblemCode::ValidationInvalid)?;
        Ok(Decimal::scaled(units, self.scale))
    }
}

impl PriceVersion {
    pub(crate) fn validate_terms(&self) -> Result<(), ProblemCode> {
        if self.exponent_version != ISO_REVISION
            || self.currency_exponent != self.currency.scale()
            || ![
                &self.key.price_ref,
                &self.seller_ref,
                &self.unit,
                &self.rounding_policy_version,
            ]
            .into_iter()
            .all(|value| valid_reference(value))
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        match &self.terms {
            PriceTerms::Fixed { amount } | PriceTerms::PerUnit { unit_price: amount } => {
                if amount.scale > 12 {
                    return Err(ProblemCode::ValidationInvalid);
                }
            }
            PriceTerms::TieredGraduated { tiers } | PriceTerms::TieredVolume { tiers } => {
                validate_tiers(tiers)?
            }
        }
        if let Some(commitment) = &self.commitment {
            commitment.validate(self.currency)?;
        }
        Ok(())
    }
}

fn validate_tiers(tiers: &[Tier]) -> Result<(), ProblemCode> {
    let mut next = Some(Decimal::ZERO);
    for tier in tiers {
        if [
            Some(tier.lower),
            tier.upper,
            Some(tier.unit_price),
            Some(tier.flat_fee),
        ]
        .into_iter()
        .flatten()
        .any(|value| value.scale > 12)
            || next.is_none_or(|lower| !lower.compare(tier.lower).is_eq())
            || tier
                .upper
                .is_some_and(|upper| !upper.compare(tier.lower).is_gt())
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        next = tier.upper;
    }
    if next.is_some() {
        return Err(ProblemCode::ValidationInvalid);
    }
    Ok(())
}

impl PriceTerms {
    pub(crate) fn raw(&self, billable: Decimal) -> Result<Decimal, ProblemCode> {
        match self {
            Self::Fixed { amount } => Ok(*amount),
            Self::PerUnit { unit_price } => billable.multiply(*unit_price),
            Self::TieredGraduated { tiers } => graduated(tiers, billable),
            Self::TieredVolume { tiers } => volume(tiers, billable),
        }
    }
}

fn graduated(tiers: &[Tier], quantity: Decimal) -> Result<Decimal, ProblemCode> {
    let mut total = Decimal::ZERO;
    for tier in tiers
        .iter()
        .take_while(|tier| quantity.compare(tier.lower).is_gt())
    {
        let top = tier
            .upper
            .filter(|upper| quantity.compare(*upper).is_gt())
            .unwrap_or(quantity);
        total = total.add(tier.charge(top.subtract(tier.lower)?)?)?;
    }
    Ok(total)
}

fn volume(tiers: &[Tier], quantity: Decimal) -> Result<Decimal, ProblemCode> {
    if quantity.units == 0 {
        return Ok(Decimal::ZERO);
    }
    let tier = tiers
        .iter()
        .find(|tier| {
            tier.upper
                .is_none_or(|upper| quantity.compare(upper).is_lt())
        })
        .ok_or(ProblemCode::ValidationInvalid)?;
    tier.charge(quantity)
}

impl Tier {
    fn charge(&self, quantity: Decimal) -> Result<Decimal, ProblemCode> {
        quantity.multiply(self.unit_price)?.add(self.flat_fee)
    }
}

impl Commitment {
    fn validate(&self, currency: CurrencyCode) -> Result<(), ProblemCode> {
        if ![
            &self.scope.billing_account_ref,
            &self.scope.component_ref,
            &self.scope.period_ref,
        ]
        .into_iter()
        .all(|value| valid_reference(value))
            || (self.minimum.is_none() && self.maximum.is_none())
            || [self.minimum, self.maximum]
                .into_iter()
                .flatten()
                .any(|bound| bound.currency != currency || bound.minor < 0)
            || matches!((self.minimum, self.maximum), (Some(min), Some(max)) if min.minor > max.minor)
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }

    pub(crate) fn apply(
        &self,
        price: &PriceVersion,
        basis: &CommitmentBasis,
        mut amount: Decimal,
    ) -> Result<Decimal, ProblemCode> {
        let billed = basis.already_billed_net;
        if basis.seller_ref != price.seller_ref
            || self.scope != basis.scope
            || billed.currency != price.currency
            || billed.minor < 0
            || !valid_reference(&basis.basis_digest)
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        let remaining = |bound: Money| {
            Decimal::scaled(
                i128::from((bound.minor - billed.minor).max(0)),
                price.currency_exponent,
            )
        };
        if let Some(minimum) = self
            .minimum
            .map(remaining)
            .filter(|min| amount.compare(*min).is_lt())
        {
            amount = minimum;
        }
        if let Some(maximum) = self
            .maximum
            .map(remaining)
            .filter(|max| amount.compare(*max).is_gt())
        {
            amount = maximum;
        }
        Ok(amount)
    }
}
