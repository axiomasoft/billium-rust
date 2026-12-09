use billium_core::{CurrencyCode, Money, MoneyAllocation, ProblemCode, RoundingMode, div_rounded};
use billium_platform::valid_reference;

use super::{Decimal, RatedMoney, TaxMode, TaxSnapshot, decimal::power};

const INVALID: ProblemCode = ProblemCode::ValidationInvalid;

impl TaxSnapshot {
    pub(crate) fn validate(&self) -> Result<(), ProblemCode> {
        if ![
            &self.snapshot_ref,
            &self.jurisdiction,
            &self.tax_code,
            &self.resolver,
            &self.resolver_version,
            &self.input_digest,
            &self.evidence_digest,
        ]
        .into_iter()
        .all(|value| valid_reference(value))
            || self.rate.scale > 8
            || self.rate.units >= 10 * power(self.rate.scale)
            || match self.mode {
                TaxMode::NoneDeclared => {
                    self.rate.units != 0
                        || !self.no_tax_reason.as_deref().is_some_and(valid_reference)
                }
                _ => self.no_tax_reason.is_some(),
            }
        {
            return Err(INVALID);
        }
        Ok(())
    }
}

pub(crate) fn subtotal(
    amount: Decimal,
    fraction: (i128, i128),
    currency: CurrencyCode,
    rounding: RoundingMode,
) -> Result<Money, ProblemCode> {
    let (elapsed, total) = fraction;
    let scale = amount.scale.max(currency.scale());
    let numerator = amount.rescale(scale)?.checked_mul(elapsed).ok_or(INVALID)?;
    let denominator = total
        .checked_mul(power(scale - currency.scale()))
        .ok_or(INVALID)?;
    let minor = i64::try_from(div_rounded(numerator, denominator, rounding).map_err(|_| INVALID)?)
        .map_err(|_| INVALID)?;
    Ok(Money::new(minor, currency))
}

/// One rounded subtotal and the exact base for tax grouping.
pub(crate) struct TaxBase {
    pub(crate) subtotal: Money,
    pub(crate) exact: Decimal,
}

pub(crate) fn allocate(
    bases: &[TaxBase],
    tax: &TaxSnapshot,
    fraction: (i128, i128),
    rounding: RoundingMode,
    currency: CurrencyCode,
) -> Result<Vec<(RatedMoney, Money)>, ProblemCode> {
    let inclusive = tax.mode == TaxMode::Inclusive;
    let (numerators, denominator) = if inclusive {
        let power = power(tax.rate.scale);
        let numerators = bases
            .iter()
            .map(|base| i128::from(base.subtotal.minor) * power)
            .collect();
        (numerators, power + tax.rate.units)
    } else {
        exclusive_quotas(bases, tax.rate, fraction, currency)?
    };
    let allocated = MoneyAllocation::allocate_quotas(currency, &numerators, denominator, rounding)
        .map_err(|_| INVALID)?;
    bases
        .iter()
        .zip(allocated.into_iter().zip(numerators))
        .map(|(base, (share, numerator))| {
            let subtotal = base.subtotal;
            let (net, tax, gross) = if inclusive {
                (
                    share,
                    subtotal.checked_sub(share).map_err(|_| INVALID)?,
                    subtotal,
                )
            } else {
                (
                    subtotal,
                    share,
                    subtotal.checked_add(share).map_err(|_| INVALID)?,
                )
            };
            let residual = i64::try_from(i128::from(share.minor) - numerator / denominator)
                .map_err(|_| INVALID)?;
            Ok((
                RatedMoney { net, tax, gross },
                Money::new(residual, currency),
            ))
        })
        .collect()
}

fn exclusive_quotas(
    bases: &[TaxBase],
    rate: Decimal,
    (elapsed, total): (i128, i128),
    currency: CurrencyCode,
) -> Result<(Vec<i128>, i128), ProblemCode> {
    let taxes = bases
        .iter()
        .map(|base| base.exact.multiply(rate))
        .collect::<Result<Vec<_>, _>>()?;
    let scale = taxes
        .iter()
        .map(|tax| tax.scale)
        .fold(currency.scale(), u8::max);
    let denominator = total
        .checked_mul(power(scale - currency.scale()))
        .ok_or(INVALID)?;
    let numerators = taxes
        .into_iter()
        .map(|tax| tax.rescale(scale)?.checked_mul(elapsed).ok_or(INVALID))
        .collect::<Result<_, _>>()?;
    Ok((numerators, denominator))
}

impl TaxBase {
    pub(crate) fn rounded(subtotal: Money) -> Self {
        Self {
            exact: Decimal::scaled(i128::from(subtotal.minor), subtotal.currency.scale()),
            subtotal,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error;

    #[test]
    fn exclusive_tax_group_matches_php_residual_vector() -> Result<(), Box<dyn Error>> {
        // PHP a3910f4 fixtures/vectors/rating/tax/residual-corrections.json.
        let currency = CurrencyCode::parse("USD")?;
        let fraction = (1, 1);
        let mode = RoundingMode::HalfUp;
        let tax = TaxSnapshot {
            snapshot_ref: "example".into(),
            mode: TaxMode::Exclusive,
            jurisdiction: "TEST".into(),
            tax_code: "TEST".into(),
            rate: "0.0725".parse()?,
            effective_date: "2026-10-17".parse()?,
            tax_point: "2026-10-17T10:00:00Z".parse()?,
            no_tax_reason: None,
            resolver: "test-resolver".into(),
            resolver_version: "1".into(),
            input_digest: "test-input".into(),
            evidence_digest: "test-evidence".into(),
        };
        let exact = "0.10".parse()?;
        let bases = [0; 3].map(|_| TaxBase {
            exact,
            subtotal: Money::new(10, currency),
        });
        let result = allocate(&bases, &tax, fraction, mode, currency)?;
        let minors: Vec<_> = result.iter().map(|(line, _)| line.tax.minor).collect();
        assert_eq!(minors, [1, 1, 0]);
        assert_eq!(result[0].0.gross.minor, 11);
        assert_eq!(result[0].1.minor, 1);
        Ok(())
    }
}
