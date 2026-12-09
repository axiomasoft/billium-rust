use std::error::Error;

use billium_core::{CurrencyCode, DecimalId, RoundingMode};
use billium_rating::{
    IncrementMode, PriceKey, PriceTerms, PriceVersion, ProrationPolicy, QuantityRules,
    RatingOccurrence, RatingPeriod, TaxMode, TaxSnapshot,
};

pub(super) fn version(terms: PriceTerms) -> Result<PriceVersion, Box<dyn Error>> {
    Ok(PriceVersion {
        seller_ref: "seller-1".into(),
        key: PriceKey {
            price_ref: "api-calls".into(),
            version: DecimalId::new(1)?,
        },
        strategy_version: 1,
        currency: CurrencyCode::parse("USD")?,
        currency_exponent: 2,
        exponent_version: "ISO4217-2026-10".into(),
        unit: "call".into(),
        quantity_rules: QuantityRules {
            scale: 3,
            conversion_numerator: DecimalId::new(1)?,
            conversion_denominator: DecimalId::new(1)?,
            billing_increment: "1".parse()?,
            increment_mode: IncrementMode::None,
        },
        terms,
        rounding_mode: RoundingMode::HalfUp,
        rounding_policy_version: "v1".into(),
        commitment: None,
    })
}

pub(super) fn occurrence(period: RatingPeriod) -> Result<RatingOccurrence, Box<dyn Error>> {
    Ok(RatingOccurrence {
        occurrence_ref: "occurrence-1".into(),
        billing_account_ref: "account-1".into(),
        agreement_ref: "agreement-1".into(),
        agreement_revision: DecimalId::new(1)?,
        period_ref: "october-2026".into(),
        period,
        source_digest: "source-1".into(),
        proration: ProrationPolicy::None,
    })
}

pub(super) fn tax() -> Result<TaxSnapshot, Box<dyn Error>> {
    Ok(TaxSnapshot {
        snapshot_ref: "tax-snapshot-1".into(),
        mode: TaxMode::Exclusive,
        jurisdiction: "TEST".into(),
        tax_code: "TEST".into(),
        rate: "0.2".parse()?,
        effective_date: "2026-10-17".parse()?,
        tax_point: "2026-10-17T10:00:00Z".parse()?,
        no_tax_reason: None,
        resolver: "test-resolver".into(),
        resolver_version: "1".into(),
        input_digest: "tax-input".into(),
        evidence_digest: "tax-evidence".into(),
    })
}
