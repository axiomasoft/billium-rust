//! Parity | Billium a3910f4 Int64::fromString (BC-MW-09) | full signed billing range.
//! AiFina e7a9319 rfc8785_440_vectors_test::domain_primitives_ulid_money_rates_qty_dates_problems_and_ring_buffer
//! checks that its Money::new rejects 1000000000000000. Both use the same minor-string wire.
//! Billium 0.1.0–0.3.0 share the currencies.json blob a6394469. The 0.3.0
//! timestamp schema permits nine fractional digits. The Rust L0 limit is six.

use billium_core::{
    BusinessDate, CurrencyCode, DateRange, DecimalId, Money, MoneyError, MonotonicUlidGenerator,
    PrefixedUlid, RationalRate, RoundingMode, UtcTimestamp, WireMoney, apply_rational_rate,
};

#[test]
fn billing_amount_above_consumer_ceiling_round_trips() {
    let wire = r#"{"currency":"RUB","minor":"1000000000000000"}"#;
    let amount: Money = serde_json::from_str(wire).unwrap();
    assert_eq!(amount.minor, 1_000_000_000_000_000);
    assert_eq!(serde_json::to_string(&amount).unwrap(), wire);
    for raw in [
        r#"["RUB","1"]"#,
        r#"{"minor":"1","currency":"RUB","minor":"2"}"#,
        r#"{"minor":"1","currency":"RUB","extra":0}"#,
        r#"{"currency":"RUB","minor":1}"#,
        r#"{"currency":"RUB","minor":"-0"}"#,
    ] {
        assert!(serde_json::from_str::<WireMoney>(raw).is_err());
    }
}

#[test]
fn currency_and_rounding_follow_the_revision() {
    let rub = CurrencyCode::parse("RUB").unwrap();
    let jpy = CurrencyCode::parse("JPY").unwrap();
    assert_eq!((rub.scale(), jpy.scale()), (2, 0));
    assert!(CurrencyCode::parse("ZZZ").is_err());
    assert!(matches!(
        Money::new(1, rub).checked_add(Money::new(1, jpy)),
        Err(MoneyError::CurrencyMismatch(..))
    ));
    // BC-MW-18: 2.5 JPY -> 2 (HALF_EVEN), 3 (HALF_UP).
    let rate = RationalRate::new(1, 2).unwrap();
    assert_eq!(
        apply_rational_rate(5, rate, RoundingMode::HalfEven).unwrap(),
        2
    );
    assert_eq!(
        apply_rational_rate(5, rate, RoundingMode::HalfUp).unwrap(),
        3
    );
}

#[test]
fn business_dates_and_utc_instants_validate_on_input() {
    let leap_day = BusinessDate::new(2024, 2, 29).unwrap();
    let range = DateRange::new(leap_day, "2024-03-01".parse().unwrap()).unwrap();
    assert_eq!(range.start().to_string(), "2024-02-29");
    assert!(BusinessDate::parse("2023-02-29").is_err());
    assert!(
        serde_json::from_str::<DateRange>(r#"{"start":"2024-03-01","end":"2024-02-29"}"#).is_err()
    );

    let wire = r#""2024-02-29T12:15:01.1200Z""#;
    let instant: UtcTimestamp = serde_json::from_str(wire).unwrap();
    assert_eq!(serde_json::to_string(&instant).unwrap(), wire);
    assert!(UtcTimestamp::parse("2024-02-29T12:15:01+00:00").is_err());
}

#[test]
fn sortable_ids_take_explicit_time_and_entropy() {
    let mut ids = MonotonicUlidGenerator::default();
    let first = ids.generate("inv", 1, 0, 0).unwrap();
    assert_eq!(first.as_str(), "inv_00000000010000000000000000");
    let next = ids.generate("inv", 0, 0, 0).unwrap();
    assert_eq!(next.as_str(), "inv_00000000010000000000000001");
    assert!(first < next);
    assert_eq!(
        PrefixedUlid::parse_with_prefix("inv", next.as_str()).unwrap(),
        next
    );
    assert!(PrefixedUlid::parse_with_prefix("pay", next.as_str()).is_err());
    let id: DecimalId = serde_json::from_str(r#""9007199254740993""#).unwrap();
    assert_eq!(serde_json::to_string(&id).unwrap(), r#""9007199254740993""#);
    assert!(serde_json::from_str::<DecimalId>("9007199254740993").is_err());
}

#[test]
fn signed_boundaries_use_widened_products_and_checked_results() {
    let rub = CurrencyCode::parse("RUB").unwrap();
    let unit = Money::new(1, rub);
    for bound in [i64::MIN, i64::MAX] {
        let money = Money::new(bound, rub);
        let wire = format!(r#"{{"currency":"RUB","minor":"{bound}"}}"#);
        assert_eq!(serde_json::from_str::<Money>(&wire).unwrap(), money);
        assert_eq!(serde_json::to_string(&money).unwrap(), wire);
        let identity = RationalRate::new(i64::MAX, i64::MAX).unwrap();
        assert_eq!(
            apply_rational_rate(bound, identity, RoundingMode::HalfEven),
            Ok(bound)
        );
        let double = RationalRate::new(2, 1).unwrap();
        assert_eq!(
            apply_rational_rate(bound, double, RoundingMode::HalfUp),
            Err(MoneyError::Overflow)
        );
    }
    assert_eq!(
        Money::new(i64::MAX, rub).checked_add(unit),
        Err(MoneyError::Overflow)
    );
    assert_eq!(
        Money::new(i64::MIN, rub).checked_sub(unit),
        Err(MoneyError::Overflow)
    );
    assert_eq!(
        RationalRate::new(1, 0),
        Err(MoneyError::NonPositiveDenominator(0))
    );
    for n in [i128::MIN, i128::MAX] {
        assert_eq!(
            billium_core::div_rounded(n, 1, RoundingMode::HalfEven),
            Ok(n)
        );
    }
    assert_eq!(
        billium_core::div_rounded(i128::MAX - 1, i128::MAX, RoundingMode::HalfUp),
        Ok(1)
    );
}
