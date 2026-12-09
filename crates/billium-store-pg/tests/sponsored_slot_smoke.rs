//! AiFina's sponsored base plus PHP Billium's 300-token overage vector.
#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/receivables.rs"]
mod ledger;
#[expect(dead_code, reason = "The smoke uses the common price and tax fixtures")]
#[path = "support/rating.rs"]
mod rating;
#[path = "support/sponsored_usage.rs"]
mod sponsored_usage;
mod support;

use std::{
    error::Error,
    time::{Duration, Instant},
};

use billium_core::{DecimalId, PrefixedUlid, ProblemCode, ProblemDetails};
use billium_ports::{CommandBus, SemanticQuery};
use billium_rating::{PriceTerms, PublishPrice, RoundingStage, TaxMode};
use billium_schedule::{
    ApplyScheduleRevision, BookSponsoredSlot, Calendar, Component, EnsureOccurrence, FoldPolicy,
    Frequency, GapPolicy, OccurrenceOutcome, Purpose, QuotePeriod, ReadCommercialCapabilities,
    ReadSponsoredSlot, ScheduleCommand, ScheduleTerms, SponsoredSlotBooking,
};
use billium_store_pg::{PgPricing, PgSchedule, TenantScope};
use billium_testkit::TestPg19;
const NOW: &str = "2026-11-15T00:00:00Z";
const BASIS: &str = "basis:ai:2026-10";
const NORMALIZATION: &str = "pool-1000/1";

fn problem(details: ProblemDetails) -> String {
    format!("{details:?}")
}

fn command<C>(number: u64, input: C) -> Result<ScheduleCommand<C>, Box<dyn Error>> {
    Ok(ScheduleCommand {
        id: ledger::id(number)?,
        received_at: NOW.parse()?,
        input,
    })
}

#[tokio::test]
async fn sponsor_pays_base_and_customer_pays_metered_overage() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let started = Instant::now();
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(
        support::TENANT,
        "sponsored-installation",
        "seller-1",
        "test",
    )?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let ctx = ledger::context(&scope)?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
         SELECT id,current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),module,'accepting',1,version,1
         FROM (VALUES ('mod_01J00000000000000000000002','rating',2),
                      ('mod_01J00000000000000000000003','schedule',3),
                      ('mod_01J00000000000000000000004','usage',1)) AS installed(id,module,version)",
    ).execute(setup.conn()).await?;
    setup.commit().await?;

    let pin = sponsored_usage::freeze_overage(store.clone(), &scope).await?;
    let pricing = PgPricing::new(store.clone());
    let schedule =
        PgSchedule::new(store.clone()).with_event_destinations(vec!["billing".into()])?;
    let mut tax = rating::tax()?;
    tax.mode = TaxMode::NoneDeclared;
    tax.rate = "0".parse()?;
    tax.no_tax_reason = Some("test-exempt".into());

    let mut legs = Vec::new();
    for (n, component, customer, account, purpose, usage, terms) in [
        (
            20,
            "sponsor-base",
            "partner",
            "partner-account",
            Purpose::RecurringCharge,
            None,
            PriceTerms::Fixed {
                amount: "120.00".parse()?,
            },
        ),
        (
            22,
            "component-1",
            "original-customer",
            "original-account",
            Purpose::UsageSettlement,
            Some(pin),
            PriceTerms::PerUnit {
                unit_price: "2.00".parse()?,
            },
        ),
    ] {
        let mut price = rating::version(terms)?;
        price.key.price_ref = component.into();
        price.currency = "RUB".parse()?;
        if usage.is_some() {
            price.unit = "token".into();
            price.strategy_version = 2;
            price.quantity_rules.scale = 9;
            price.quantity_rules.conversion_denominator = DecimalId::new(1000)?;
        }
        pricing
            .dispatch(
                &scope,
                component,
                PublishPrice {
                    id: ledger::id(n)?,
                    received_at: NOW.parse()?,
                    price: price.clone(),
                },
            )
            .await
            .map_err(problem)?;
        let terms = ScheduleTerms {
            component: Component {
                component_ref: component.into(),
                customer_ref: customer.into(),
                billing_account_ref: account.into(),
                agreement_ref: "agreement-1".into(),
                price: price.key,
            },
            purpose,
            calendar: Calendar {
                anchor_local: "2026-10-01T00:00:00".parse()?,
                timezone: "Etc/UTC".into(),
                frequency: Frequency::Month,
                interval_count: 1,
                end_of_month: false,
                dst_fold_policy: FoldPolicy::EarlierOffset,
                dst_gap_policy: GapPolicy::ShiftForward,
                cutoff_seconds: 0,
            },
        };
        let quote = schedule
            .execute(
                &scope,
                QuotePeriod {
                    terms: terms.clone(),
                    ordinal: 0,
                },
            )
            .await
            .map_err(problem)?;
        let schedule_ref = PrefixedUlid::from_parts("sch", 0, 0, n)?;
        let revision = schedule
            .dispatch(
                &ctx,
                component,
                command(
                    n + 1,
                    ApplyScheduleRevision {
                        schedule_ref: schedule_ref.clone(),
                        expected_revision: None,
                        terms,
                        quote_ordinal: 0,
                        quote_digest: quote.digest,
                    },
                )?,
            )
            .await
            .map_err(problem)?;
        ledger::accepted(&revision)?;
        legs.push(EnsureOccurrence {
            schedule_ref,
            schedule_revision: DecimalId::new(1)?,
            ordinal: 0,
            tax: tax.clone(),
            rounding_stage: RoundingStage::AfterTax,
            usage,
            commitment_basis: None,
            due_policy: None,
            no_charge: None,
        });
    }

    let book = |revision| -> Result<_, Box<dyn Error>> {
        Ok(BookSponsoredSlot {
            assignment_ref: "app:accounting:customer-1".into(),
            assignment_revision: DecimalId::new(revision)?,
            commercial_basis_ref: BASIS.into(),
            normalization_ref: NORMALIZATION.into(),
            base: legs[0].clone(),
            overage: legs[1].clone(),
        })
    };
    let mut invalid = book(1)?;
    invalid.overage.tax.rate = "0.2".parse()?;
    let refusal = schedule
        .dispatch(&ctx, "invalid-overage", command(27, invalid)?)
        .await
        .expect_err("invalid tax in the second leg must roll back the sponsor charge");
    assert_eq!(refusal.code(), ProblemCode::ValidationInvalid);

    let receipt = schedule
        .dispatch(&ctx, "sponsored", command(24, book(1)?)?)
        .await
        .map_err(problem)?;
    let replay = schedule
        .dispatch(&ctx, "sponsored", command(25, book(1)?)?)
        .await
        .map_err(problem)?;
    assert!(replay.replayed);
    assert_eq!(receipt.result, replay.result);
    let duplicate = schedule
        .dispatch(&ctx, "transport-retry", command(26, book(1)?)?)
        .await
        .map_err(problem)?;
    assert_eq!(receipt.result, duplicate.result);

    let booking: SponsoredSlotBooking = ledger::accepted(&receipt)?.decode()?;
    let read = schedule
        .execute(&scope, ReadSponsoredSlot(booking.id.clone()))
        .await
        .map_err(problem)?
        .ok_or("missing sponsored booking")?;
    assert_eq!(
        read.base.period.service_period,
        read.overage.period.service_period
    );
    assert_eq!(
        read.overage.period.service_period.start.to_string(),
        "2026-10-01T00:00:00Z"
    );
    assert_eq!(
        read.overage.period.service_period.end.to_string(),
        "2026-11-01T00:00:00Z"
    );
    assert_eq!(
        (read.base.gross.minor, read.overage.gross.minor),
        (12_000, 60)
    );
    let foreign = TenantScope::new(
        support::TENANT,
        "sponsored-installation",
        "seller-2",
        "test",
    )?;
    assert!(
        schedule
            .execute(&foreign, ReadSponsoredSlot(booking.id))
            .await
            .map_err(problem)?
            .is_none()
    );

    let mut tx = store.begin_read(&scope).await?;
    let obligations: Vec<(String, String, String, i64, String, String)> = sqlx::query_as(
        "SELECT billing_account_ref,customer_ref,currency,amount_due_minor,basis_ref,obligation_ref
         FROM billium_obligation ORDER BY amount_due_minor DESC",
    )
    .fetch_all(tx.conn())
    .await?;
    assert_eq!(obligations.len(), 2);
    for (
        ((account, customer, currency, amount, basis, reference), occurrence),
        (expected_account, expected_customer, expected_amount),
    ) in obligations
        .into_iter()
        .zip([&read.base, &read.overage])
        .zip([
            ("partner-account", "partner", 12_000),
            ("original-account", "original-customer", 60),
        ])
    {
        assert_eq!(
            (
                account.as_str(),
                customer.as_str(),
                currency.as_str(),
                amount
            ),
            (expected_account, expected_customer, "RUB", expected_amount)
        );
        assert_eq!(basis, format!("rating:{}", occurrence.rated_basis_ref));
        let OccurrenceOutcome::Obligated { obligation_ref } = &occurrence.outcome else {
            return Err("missing obligation link".into());
        };
        assert_eq!(reference, obligation_ref.as_str());
    }
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT type FROM billium_outbox_event WHERE receipt_id=$1 ORDER BY type",
    )
    .bind(receipt.id.as_str())
    .fetch_all(tx.conn())
    .await?;
    assert_eq!(
        events,
        [
            "obligation.created.v1",
            "obligation.created.v1",
            "rating.basis.frozen.v1",
            "rating.basis.frozen.v1",
            "schedule.occurrence.ensured.v1",
            "schedule.occurrence.ensured.v1",
            "schedule.sponsored_slot.booked.v1",
        ]
    );
    let duplicate_events: i64 =
        sqlx::query_scalar("SELECT count(*) FROM billium_outbox_event WHERE receipt_id=$1")
            .bind(duplicate.id.as_str())
            .fetch_one(tx.conn())
            .await?;
    assert_eq!(duplicate_events, 0);
    tx.commit().await?;

    let capabilities = schedule
        .execute(&scope, ReadCommercialCapabilities)
        .await
        .map_err(problem)?;
    if let Some(path) = std::env::var_os("BILLIUM_COMMERCIAL_CAPABILITIES_OUTPUT") {
        std::fs::write(path, capabilities.canonical()?)?;
    }
    eprintln!(
        "PG 19 smoke after container startup: {:?}",
        started.elapsed()
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "smoke took {:?}",
        started.elapsed()
    );
    Ok(())
}
