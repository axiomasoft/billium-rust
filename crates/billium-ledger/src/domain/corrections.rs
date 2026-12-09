use billium_core::{Money, MoneyError, ProblemCode};

/// Apply a signed change to a locked balance, checking currency and bounds.
pub fn adjusted_balance(open: Money, delta: Money) -> Result<Money, ProblemCode> {
    if delta.minor == 0 || delta.minor == i64::MIN {
        return Err(ProblemCode::ValidationInvalid);
    }
    let balance = open.checked_add(delta).map_err(|error| match error {
        MoneyError::CurrencyMismatch(..) => ProblemCode::MoneyCurrencyMismatch,
        _ => ProblemCode::ValidationInvalid,
    })?;
    if balance.minor < 0 {
        return Err(ProblemCode::AllocationExceedsOpen);
    }
    Ok(balance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_adjustments_and_partial_bundle_credit_preserve_each_minor() {
        let eur = |minor| Money::new(minor, "EUR".parse().expect("currency"));
        assert_eq!(adjusted_balance(eur(1191), eur(-600)), Ok(eur(591)));
        assert_eq!(adjusted_balance(eur(358), eur(-179)), Ok(eur(179)));
        assert_eq!(
            adjusted_balance(eur(179), eur(-180)),
            Err(ProblemCode::AllocationExceedsOpen)
        );
        assert_eq!(
            adjusted_balance(eur(i64::MAX), eur(1)),
            Err(ProblemCode::ValidationInvalid)
        );
    }
}
