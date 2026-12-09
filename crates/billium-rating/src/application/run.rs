use std::collections::HashMap;

use billium_core::{Money, PrefixedUlid, ProblemCode, scan_json_strict};
use billium_platform::valid_reference;
use serde::Serialize;

use crate::{
    BookRatingInput, FrozenBasis, FrozenComponent, PricingInput, ProrationPolicy, RatedLine,
    RatedMoney, RatedResult, RatingRun, RoundingStage, StrategyId, StrategyRegistry, TaxMode,
    domain::tax::{self, TaxBase},
};

const INVALID: ProblemCode = ProblemCode::ValidationInvalid;

/// Deterministic rating application over frozen source inputs.
pub struct RatingEngine;

impl RatingEngine {
    /// Validate occurrence references and require unique, ordered components.
    pub fn validate_input(input: &BookRatingInput) -> Result<(), ProblemCode> {
        let occurrence = &input.occurrence;
        if ![
            &occurrence.occurrence_ref,
            &occurrence.billing_account_ref,
            &occurrence.agreement_ref,
            &occurrence.period_ref,
            &occurrence.source_digest,
        ]
        .into_iter()
        .all(|value| valid_reference(value))
            || !(1..=500).contains(&input.components.len())
            || input
                .components
                .iter()
                .any(|line| !valid_reference(&line.component_ref))
        {
            return Err(INVALID);
        }
        if input
            .components
            .windows(2)
            .any(|lines| lines[0].component_ref >= lines[1].component_ref)
        {
            return Err(INVALID);
        }
        Ok(())
    }

    /// Build a run from its exact inputs and bind its result to the basis digest.
    pub fn run(run_ref: PrefixedUlid, basis: FrozenBasis) -> Result<RatingRun, ProblemCode> {
        let result = calculate(&basis)?;
        let basis_digest = digest(&basis)?;
        let rated_digest = digest(&(&basis_digest, &result))?;
        Ok(RatingRun {
            run_ref,
            basis_digest,
            rated_digest,
            basis,
            result,
        })
    }

    /// Rerun a stored basis and check its result and both original digests.
    pub fn replay(stored: RatingRun) -> Result<RatingRun, ProblemCode> {
        let rerun = Self::run(stored.run_ref.clone(), stored.basis.clone())
            .map_err(|_| ProblemCode::LookupUnavailable)?;
        if rerun != stored {
            return Err(ProblemCode::LookupUnavailable);
        }
        Ok(rerun)
    }
}

fn digest(value: &impl Serialize) -> Result<String, ProblemCode> {
    let bytes = serde_json::to_vec(value).map_err(|_| INVALID)?;
    scan_json_strict(&bytes)
        .and_then(|document| document.envelope_digest("digest"))
        .map_err(|_| INVALID)
}

fn calculate(basis: &FrozenBasis) -> Result<RatedResult, ProblemCode> {
    let currency = basis.components.first().ok_or(INVALID)?.price.currency;
    let fraction = basis.fraction.ratio()?;
    let zero = Money::new(0, currency);
    let empty = RatedMoney {
        net: zero,
        tax: zero,
        gross: zero,
    };
    let mut groups = HashMap::<_, Vec<_>>::new();
    let mut lines = Vec::with_capacity(basis.components.len());
    for component in &basis.components {
        let price = &component.price;
        let input = &component.input;
        let tax = &input.tax;
        validate_component(basis, component)?;
        if price.currency != currency {
            return Err(INVALID);
        }
        let quote = StrategyRegistry::quote(
            price,
            &PricingInput {
                quantity: component.usage.as_ref().map(|usage| usage.quantity),
                commitment_basis: input.commitment_basis.clone(),
            },
        )?;
        let subtotal = tax::subtotal(quote.priced_amount, fraction, currency, price.rounding_mode)?;
        let rounded =
            input.rounding_stage == RoundingStage::BeforeTax || price.commitment.is_some();
        let base = if rounded {
            TaxBase::rounded(subtotal)
        } else {
            TaxBase {
                exact: quote.priced_amount,
                subtotal,
            }
        };
        let group = (
            price
                .commitment
                .as_ref()
                .map(|_| input.component_ref.as_str()),
            &tax.jurisdiction,
            &tax.tax_code,
            tax.mode,
            tax.rate.to_string(),
            &tax.no_tax_reason,
            &price.rounding_policy_version,
            price.rounding_mode,
            rounded,
        );
        groups.entry(group).or_default().push((lines.len(), base));
        lines.push(RatedLine {
            component_ref: input.component_ref.clone(),
            billable_quantity: quote.billable_quantity,
            priced_amount: quote.priced_amount.to_string(),
            money: empty,
            residual: zero,
        });
    }
    for (group, entries) in groups {
        let (_, _, _, _, _, _, _, rounding, rounded) = group;
        let (indices, bases): (Vec<_>, Vec<_>) = entries.into_iter().unzip();
        let tax = &basis.components[indices[0]].input.tax;
        let fraction = if rounded { (1, 1) } else { fraction };
        for (index, (money, residual)) in indices
            .into_iter()
            .zip(tax::allocate(&bases, tax, fraction, rounding, currency)?)
        {
            lines[index].money = money;
            lines[index].residual = residual;
        }
    }
    let totals = lines.iter().try_fold(empty, |sum, line| {
        sum.checked_add(line.money).map_err(|_| INVALID)
    })?;
    Ok(RatedResult { lines, totals })
}

fn validate_component(basis: &FrozenBasis, component: &FrozenComponent) -> Result<(), ProblemCode> {
    let input = &component.input;
    let price = &component.price;
    let occurrence = &basis.occurrence;
    input.tax.validate()?;
    if price.seller_ref != basis.seller_ref
        || price.key != input.price
        || component.usage.as_ref().map(|usage| &usage.source) != input.usage.as_ref()
        || (component.usage.is_none() && price.terms.strategy_id() != StrategyId::Fixed)
        || price.commitment.as_ref().is_some_and(|commitment| {
            commitment.scope.billing_account_ref != occurrence.billing_account_ref
                || commitment.scope.component_ref != input.component_ref
                || commitment.scope.period_ref != occurrence.period_ref
                || occurrence.proration != ProrationPolicy::None
                || input.tax.mode == TaxMode::Inclusive
        })
    {
        return Err(INVALID);
    }
    Ok(())
}
