//! PHP pricing vectors through the production pricing command and semantic queries.
#[path = "support/isolation.rs"]
mod isolation;
#[path = "support/publication.rs"]
mod publication;
#[path = "support/rating.rs"]
mod rating;
mod support;

use billium_core::{DecimalId, Money, PrefixedUlid, ProblemCode};
use billium_ports::{CommandBus, SemanticQuery};
use billium_rating::{
    Commitment, CommitmentBasis, CommitmentScope, PriceTerms, PriceVersion, PricingInput,
    PublishPrice, QuotePrice, ReadPrice, StrategyRegistry, Tier,
};
use billium_store_pg::{PgPricing, TenantScope};
use billium_testkit::TestPg19;
use rating::{occurrence, tax, version};
use std::{
    error::Error,
    time::{Duration, Instant},
};

fn publish(number: u64, price: &PriceVersion) -> Result<PublishPrice, Box<dyn Error>> {
    Ok(PublishPrice {
        id: PrefixedUlid::from_parts("cmd", 0, 0, number)?,
        received_at: "2026-10-17T10:00:05Z".parse()?,
        price: price.clone(),
    })
}

#[tokio::test]
async fn published_tiers_match_php_at_the_boundary() -> Result<(), Box<dyn Error>> {
    let fixture = support::Fixture::install(TestPg19::shared()?).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "pricing-installation", "seller-1", "test")?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
         VALUES ('mod_01J00000000000000000000000',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'platform','accepting',1,1,1),
                ('mod_01J00000000000000000000001',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'rating','accepting',1,2,1)",
    )
    .execute(setup.conn()).await?;
    setup.commit().await?;

    let start = Instant::now();
    let pricing = PgPricing::new(store.clone()).with_event_destinations(vec!["billing".into()])?;
    // PHP a3910f4 fixtures/vectors/rating/strategies/tier-boundaries.json.
    let tiers = vec![
        Tier {
            lower: "0".parse()?,
            upper: Some("100".parse()?),
            unit_price: "1".parse()?,
            flat_fee: "0".parse()?,
        },
        Tier {
            lower: "100".parse()?,
            upper: None,
            unit_price: "0.8".parse()?,
            flat_fee: "0".parse()?,
        },
    ];
    let graduated = version(PriceTerms::TieredGraduated {
        tiers: tiers.clone(),
    })?;
    let mut volume = version(PriceTerms::TieredVolume { tiers })?;
    volume.key.version = DecimalId::new(2)?;
    let (_, other_store) = fixture.connect().await?;
    let peer = PgPricing::new(other_store).with_event_destinations(vec!["billing".into()])?;
    let downtime = publication::interrupt(
        TestPg19::shared()?,
        pricing.dispatch(&scope, "graduated", publish(1, &graduated)?),
    )
    .await?;
    assert!(
        pricing
            .execute(
                &scope,
                ReadPrice {
                    key: graduated.key.clone()
                }
            )
            .await
            .map_err(|p| p.title)?
            .is_none()
    );
    let (a, b) = tokio::join!(
        pricing.dispatch(&scope, "graduated", publish(1, &graduated)?),
        peer.dispatch(&scope, "graduated", publish(2, &graduated)?)
    );
    let (a, b) = (a.map_err(|p| p.title)?, b.map_err(|p| p.title)?);
    assert_ne!(a.replayed, b.replayed);
    assert_eq!((a.id, a.result), (b.id, b.result));
    pricing
        .dispatch(&scope, "graduated-again", publish(3, &graduated)?)
        .await
        .map_err(|p| p.title)?;
    let mut changed = volume.clone();
    changed.key = graduated.key.clone();
    assert_eq!(
        pricing
            .dispatch(&scope, "conflict", publish(4, &changed)?)
            .await
            .err(),
        Some(ProblemCode::IdempotencyConflict.into())
    );
    pricing
        .dispatch(&scope, "volume", publish(5, &volume)?)
        .await
        .map_err(|p| p.title)?;

    for (price, quantity, raw, minor) in [
        (&graduated, "0", "0", 0),
        (&graduated, "100", "100.000", 10_000),
        (&graduated, "150", "140.0000", 14_000),
        (&volume, "100", "80.0000", 8_000),
        (&volume, "150", "120.0000", 12_000),
    ] {
        let quote = pricing
            .execute(
                &scope,
                QuotePrice {
                    key: price.key.clone(),
                    input: PricingInput {
                        quantity: Some(quantity.parse()?),
                        commitment_basis: None,
                    },
                },
            )
            .await
            .map_err(|p| p.title)?
            .ok_or("missing published price")?;
        assert_eq!(quote.raw_amount.to_string(), raw);
        assert_eq!(quote.subtotal, Money::new(minor, price.currency));
    }

    let another_seller =
        TenantScope::new(support::TENANT, "pricing-installation", "seller-2", "test")?;
    assert!(
        pricing
            .execute(
                &another_seller,
                ReadPrice {
                    key: graduated.key.clone()
                }
            )
            .await
            .map_err(|p| p.title)?
            .is_none()
    );
    let mut read = store.begin_read(&scope).await?;
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM billium_rating_price_version),
                (SELECT count(*) FROM billium_idempotency_receipt WHERE command_kind='rating.price_version.publish.v1'),
                (SELECT count(*) FROM billium_outbox_event WHERE type='rating.price_version.published.v1'),
                (SELECT count(*) FROM billium_outbox_delivery WHERE destination_ref='billing')",
    )
    .fetch_one(read.conn())
    .await?;
    read.commit().await?;
    assert_eq!(counts, (2, 3, 2, 2));
    isolation::assert_isolated(
        &store,
        &scope,
        isolation::tables!["billium_rating_price_version"],
    )
    .await?;
    frozen_booking_smoke(&pricing, &peer, &store, &scope, &another_seller).await?;
    assert!(start.elapsed() - downtime < Duration::from_secs(5));
    let mut unit = version(PriceTerms::PerUnit {
        unit_price: "0.005".parse()?,
    })?;
    unit.key.price_ref = "token-rate".into();
    unit.unit = "token".into();
    pricing
        .dispatch(&scope, "unit-one", publish(60, &unit)?)
        .await
        .map_err(|p| p.title)?;
    let v1 = unit.key.clone();
    unit.key.version = DecimalId::new(2)?;
    unit.strategy_version = 2;
    unit.quantity_rules.conversion_denominator = DecimalId::new(1000)?;
    let (a, b) = tokio::join!(
        pricing.dispatch(&scope, "unit-two", publish(61, &unit)?),
        peer.dispatch(&scope, "unit-alias", publish(62, &unit)?)
    );
    assert_eq!(
        a.map_err(|p| p.title)?.result,
        b.map_err(|p| p.title)?.result
    );
    TestPg19::shared()?.restart()?;
    for (key, minor) in [(v1, 500), (unit.key.clone(), 1)] {
        let quoted = pricing
            .execute(
                &scope,
                QuotePrice {
                    key,
                    input: PricingInput {
                        quantity: Some("1000".parse()?),
                        commitment_basis: None,
                    },
                },
            )
            .await
            .map_err(|p| p.title)?
            .ok_or("missing price")?;
        assert_eq!(quoted.subtotal.minor, minor);
    }
    unit.quantity_rules.scale = 12;
    unit.quantity_rules.conversion_denominator = DecimalId::new(1_000_000_000_000)?;
    let single = PricingInput {
        quantity: Some("1".parse()?),
        commitment_basis: None,
    };
    assert_eq!(
        StrategyRegistry::quote(&unit, &single)?
            .billable_quantity
            .to_string(),
        "0.000000000001"
    );
    unit.quantity_rules.scale = 11;
    assert_eq!(
        StrategyRegistry::validate(&unit),
        Err(ProblemCode::ValidationInvalid)
    );
    unit.quantity_rules.scale = 3;
    unit.quantity_rules.conversion_denominator = DecimalId::new(1000)?;
    for (currency, exponent, price) in
        [("JPY", 0, "2.5"), ("USD", 2, "0.025"), ("KWD", 3, "0.0025")]
    {
        unit.currency = currency.parse()?;
        unit.currency_exponent = exponent;
        unit.terms = PriceTerms::PerUnit {
            unit_price: price.parse()?,
        };
        for (mode, minor) in [
            (billium_core::RoundingMode::HalfUp, 3),
            (billium_core::RoundingMode::HalfEven, 2),
        ] {
            unit.rounding_mode = mode;
            let input = PricingInput {
                quantity: Some("1000".parse()?),
                commitment_basis: None,
            };
            assert_eq!(
                StrategyRegistry::quote(&unit, &input)?.subtotal,
                Money::new(minor, unit.currency)
            );
        }
    }
    Ok(())
}

#[test]
fn fixed_per_unit_conversion_and_period_commitment_match_php() -> Result<(), Box<dyn Error>> {
    // PHP a3910f4 PricingStrategyTest.
    let fixed = version(PriceTerms::Fixed {
        amount: "49.00".parse()?,
    })?;
    let mut input = PricingInput {
        quantity: None,
        commitment_basis: None,
    };
    assert_eq!(
        StrategyRegistry::quote(&fixed, &input)?.subtotal.minor,
        4_900
    );

    let mut unit = version(PriceTerms::PerUnit {
        unit_price: "0.0125".parse()?,
    })?;
    input.quantity = Some("1234.5".parse()?);
    let quote = StrategyRegistry::quote(&unit, &input)?;
    assert_eq!(quote.raw_amount.to_string(), "15.4312500");
    assert_eq!(quote.subtotal.minor, 1_543);

    unit.strategy_version = 2;
    unit.quantity_rules.scale = 1;
    unit.quantity_rules.conversion_denominator = DecimalId::new(3)?;
    assert_eq!(
        StrategyRegistry::validate(&unit),
        Err(ProblemCode::ValidationInvalid)
    );
    unit.quantity_rules.conversion_numerator = DecimalId::new(3)?;
    unit.quantity_rules.conversion_denominator = DecimalId::new(2)?;
    unit.terms = PriceTerms::PerUnit {
        unit_price: "1".parse()?,
    };
    input.quantity = Some("2".parse()?);
    assert_eq!(StrategyRegistry::quote(&unit, &input)?.subtotal.minor, 300);

    unit.quantity_rules.conversion_numerator = DecimalId::new(1)?;
    unit.quantity_rules.conversion_denominator = DecimalId::new(1)?;
    let scope = CommitmentScope {
        billing_account_ref: "customer".into(),
        component_ref: "api".into(),
        period_ref: "p1".into(),
    };
    unit.commitment = Some(Commitment {
        scope: scope.clone(),
        minimum: Some(Money::new(20_000, unit.currency)),
        maximum: Some(Money::new(50_000, unit.currency)),
    });
    for (quantity, already, expected) in [
        ("140", 0, 20_000),
        ("600", 0, 50_000),
        ("40", 15_000, 5_000),
        ("140", 15_000, 14_000),
        ("10", 60_000, 0),
    ] {
        input.quantity = Some(quantity.parse()?);
        input.commitment_basis = Some(CommitmentBasis {
            seller_ref: unit.seller_ref.clone(),
            scope: scope.clone(),
            already_billed_net: Money::new(already, unit.currency),
            basis_digest: "frozen".into(),
        });
        assert_eq!(
            StrategyRegistry::quote(&unit, &input)?.subtotal.minor,
            expected
        );
    }
    Ok(())
}

async fn frozen_booking_smoke(
    pricing: &PgPricing,
    peer: &PgPricing,
    store: &billium_store_pg::PgStore,
    scope: &TenantScope,
    another_seller: &TenantScope,
) -> Result<(), Box<dyn Error>> {
    use billium_platform::ReceiptResult;
    use billium_rating::{
        BookRating, BookRatingInput, RatingComponent, RatingPeriod, ReplayRating, RoundingStage,
    };
    use serde::Deserialize;

    let mut price = version(PriceTerms::Fixed {
        amount: "100".parse()?,
    })?;
    price.key.price_ref = "fixed-occurrence".into();
    pricing
        .dispatch(scope, "fixed-v1", publish(6, &price)?)
        .await
        .map_err(|p| p.title)?;
    let tax = tax()?;
    let input = BookRatingInput {
        occurrence: occurrence(RatingPeriod {
            start: "2026-10-17T10:00:00Z".parse()?,
            end: "2026-10-17T11:00:00Z".parse()?,
        })?,
        components: vec![RatingComponent {
            component_ref: "fixed-component".into(),
            price: price.key.clone(),
            usage: None,
            tax: tax.clone(),
            rounding_stage: RoundingStage::AfterTax,
            commitment_basis: None,
        }],
    };
    let book = |number, input| -> Result<BookRating, Box<dyn Error>> {
        Ok(BookRating {
            id: PrefixedUlid::from_parts("cmd", 0, 0, number)?,
            received_at: "2026-10-17T10:00:05Z".parse()?,
            input,
        })
    };
    let (first, duplicate) = tokio::join!(
        pricing.dispatch(scope, "book", book(7, input.clone())?),
        peer.dispatch(scope, "another-key", book(9, input.clone())?)
    );
    let (first, duplicate) = (first.map_err(|p| p.title)?, duplicate.map_err(|p| p.title)?);
    let replay = pricing
        .dispatch(scope, "book", book(8, input.clone())?)
        .await
        .map_err(|p| p.title)?;
    assert!(!first.replayed && replay.replayed && !duplicate.replayed);
    assert_eq!(first.id, replay.id);
    assert_eq!(first.result, replay.result);
    assert_eq!(first.result, duplicate.result);
    let ReceiptResult::Accepted { body, .. } = first.result else {
        return Err("missing booking receipt".into());
    };
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Booking {
        run_ref: PrefixedUlid,
        rated_digest: String,
    }
    let booking: Booking = body.decode()?;
    let query = || ReplayRating {
        run_ref: booking.run_ref.clone(),
    };
    let before = pricing
        .execute(scope, query())
        .await
        .map_err(|p| p.title)?
        .ok_or("missing run")?;

    let mut changed = input;
    price.key.version = DecimalId::new(2)?;
    price.terms = PriceTerms::Fixed {
        amount: "999".parse()?,
    };
    pricing
        .dispatch(scope, "fixed-v2", publish(10, &price)?)
        .await
        .map_err(|p| p.title)?;
    changed.components[0].price = price.key.clone();
    changed.components[0].tax.rate = "0.9".parse()?;
    for (number, key) in [(11, "book"), (12, "changed-booking")] {
        assert_eq!(
            pricing
                .dispatch(scope, key, book(number, changed.clone())?)
                .await
                .err(),
            Some(ProblemCode::IdempotencyConflict.into())
        );
    }

    // PHP a3910f4 RatingPipelineSnapshotTest and PricingStrategyTest's fixed price path.
    let after = pricing
        .execute(scope, query())
        .await
        .map_err(|p| p.title)?
        .ok_or("missing replay")?;
    assert_eq!(before, after);
    assert_eq!(
        after.basis.components[0].price.key.version,
        DecimalId::new(1)?
    );
    assert_eq!(after.basis.components[0].input.tax, tax);
    assert_eq!(
        after.basis.occurrence.period.start.to_string(),
        "2026-10-17T10:00:00Z"
    );
    assert_eq!(after.rated_digest, booking.rated_digest);
    let money = after.result.lines[0].money;
    assert_eq!(
        (money.net.minor, money.tax.minor, money.gross.minor),
        (10_000, 2_000, 12_000)
    );
    assert_eq!(after.result.totals, money);
    assert!(
        pricing
            .execute(another_seller, query())
            .await
            .map_err(|p| p.title)?
            .is_none()
    );

    let mut tx = store.begin_read(scope).await?;
    let count: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM billium_rating_run),
                (SELECT count(*) FROM billium_idempotency_receipt WHERE command_kind='rating.book.v1'),
                (SELECT count(*) FROM billium_outbox_event WHERE type='rating.basis.frozen.v1')",
    )
    .fetch_one(tx.conn())
    .await?;
    tx.commit().await?;
    assert_eq!(count, (1, 2, 1));
    Ok(())
}
