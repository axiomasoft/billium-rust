use super::*;

pub(super) async fn metered_rating_smoke(
    store: billium_store_pg::PgStore,
    scope: &TenantScope,
    snapshot: &billium_usage::AggregateSnapshot,
) -> Result<(), Box<dyn Error>> {
    use billium_core::DecimalId;
    use billium_rating::{
        BookRating, BookRatingInput, PriceTerms, PublishPrice, RatingComponent, RatingPeriod,
        ReplayRating, RoundingStage, UsageRevision,
    };
    use billium_store_pg::PgPricing;

    let pricing = PgPricing::new(store);
    let mut price = rating::version(PriceTerms::PerUnit {
        unit_price: "1".parse()?,
    })?;
    price.quantity_rules.scale = 9;
    pricing
        .dispatch(
            scope,
            "metered-price",
            PublishPrice {
                id: PrefixedUlid::from_parts("cmd", 0, 0, 12)?,
                received_at: NOW.parse()?,
                price: price.clone(),
            },
        )
        .await
        .map_err(|p| p.title)?;
    let period = &snapshot.content.window.interval;
    let input = BookRatingInput {
        occurrence: rating::occurrence(RatingPeriod {
            start: period.start,
            end: period.end,
        })?,
        components: vec![RatingComponent {
            component_ref: "metered-component".into(),
            price: price.key,
            usage: Some(UsageRevision {
                snapshot_ref: snapshot.snapshot_ref.clone(),
                snapshot_digest: snapshot.snapshot_digest.clone(),
                group: snapshot.content.window.group.clone(),
            }),
            tax: rating::tax()?,
            rounding_stage: RoundingStage::AfterTax,
            commitment_basis: None,
        }],
    };
    let book = |number, input| -> Result<BookRating, Box<dyn Error>> {
        Ok(BookRating {
            id: PrefixedUlid::from_parts("cmd", 0, 0, number)?,
            received_at: NOW.parse()?,
            input,
        })
    };
    let mut wrong = input.clone();
    if let Some(usage) = &mut wrong.components[0].usage {
        usage.snapshot_digest = "sha256:wrong".into();
    }
    assert_eq!(
        pricing
            .dispatch(scope, "metered-book", book(13, wrong)?)
            .await
            .err(),
        Some(ProblemCode::UsageConflict.into())
    );
    let receipt = pricing
        .dispatch(scope, "metered-book", book(14, input)?)
        .await
        .map_err(|p| p.title)?;
    assert!(!receipt.replayed);
    let run = pricing
        .execute(
            scope,
            ReplayRating {
                run_ref: PrefixedUlid::from_parts("rat", 0, 0, 14)?,
            },
        )
        .await
        .map_err(|p| p.title)?
        .ok_or("missing metered run")?;
    let source = run.basis.components[0]
        .usage
        .as_ref()
        .ok_or("missing usage evidence")?;
    assert_eq!(source.revision, DecimalId::new(1)?);
    assert_eq!(source.source.snapshot_digest, snapshot.snapshot_digest);
    assert_eq!(source.frontier_digest, snapshot.frontier.digest);
    assert_eq!(
        run.result.lines[0].billable_quantity.to_string(),
        "12.000000001"
    );
    let money = run.result.totals;
    assert_eq!(
        (money.net.minor, money.tax.minor, money.gross.minor),
        (1200, 240, 1440)
    );
    Ok(())
}
