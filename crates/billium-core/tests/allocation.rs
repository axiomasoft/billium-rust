//! Public API smoke and parity checks. Billium a3910f4, BC-MW-15/16,
//! fixtures/vectors/money/allocation/{one-minor-three-equal,negative-three-equal}.
//! AiFina e7a9319, MoneyAllocation::allocate_indexed, positional parity.

use billium_core::{AllocationError, Money, MoneyAllocation};

#[test]
fn one_minor_three_equal() {
    let total: Money = serde_json::from_str(r#"{"currency":"USD","minor":"1"}"#).unwrap();
    let parts = MoneyAllocation::allocate_indexed(total, &[1, 1, 1]).unwrap();
    assert_eq!(
        serde_json::to_string(&parts).unwrap(),
        r#"[{"currency":"USD","minor":"1"},{"currency":"USD","minor":"0"},{"currency":"USD","minor":"0"}]"#
    );
}

#[test]
fn negative_three_equal() {
    let usd = "USD".parse().unwrap();
    let parts = MoneyAllocation::allocate_indexed(Money::new(-100, usd), &[1, 1, 1]).unwrap();
    assert_eq!(parts, [-34, -33, -33].map(|n| Money::new(n, usd)));
}

#[test]
fn smaller_index_wins_equal_nonzero_remainders_even_with_different_weights() {
    let rub = "RUB".parse().unwrap();
    for sign in [-1, 1] {
        let total = Money::new(sign * 2, rub);
        // Quotas 0, 0.5, 1.5. Both nonzero remainders are equal.
        let parts = MoneyAllocation::allocate_indexed(total, &[0, 1, 3]).unwrap();
        assert_eq!(parts, [0, sign, sign].map(|n| Money::new(n, rub)));
    }
}

#[test]
fn shares_conserve_money_and_reverse_exactly() {
    let kwd = "KWD".parse().unwrap();
    for minor in 0..=50 {
        for weights in [[1, 1, 1], [0, 7, 2], [5, 3, 5]] {
            let parts =
                |n| MoneyAllocation::allocate_indexed(Money::new(n, kwd), &weights).unwrap();
            let credits = parts(minor);
            assert_eq!(credits.iter().map(|p| p.minor).sum::<i64>(), minor);
            for (credit, refund) in credits.iter().zip(parts(-minor)) {
                assert!(credit.minor >= 0);
                assert_eq!(credit.currency, kwd);
                assert_eq!(refund, Money::new(-credit.minor, kwd));
            }
        }
    }
}

#[test]
fn invalid_weights_rejected_even_for_zero_money() {
    let zero = Money::new(0, "USD".parse().unwrap());
    for (weights, err) in [
        (&[][..], AllocationError::EmptyBuckets),
        (&[0, 0], AllocationError::ZeroTotalWeight),
        (&[-1, 2], AllocationError::NegativeWeight),
    ] {
        assert_eq!(MoneyAllocation::allocate_indexed(zero, weights), Err(err));
    }
}
