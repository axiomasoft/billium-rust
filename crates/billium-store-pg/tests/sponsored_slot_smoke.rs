//! AiFina's sponsored base plus PHP Billium's 300-token overage vector.
#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/receivables.rs"]
mod ledger_fixture;
use ledger_fixture as ledger;
#[path = "support/ledger.rs"]
mod financial;
#[path = "support/issued_usage.rs"]
mod issued_usage;
#[path = "support/publication.rs"]
mod publication;
#[expect(dead_code, reason = "The smoke uses the common price and tax fixtures")]
#[path = "support/rating.rs"]
mod rating;
#[path = "support/slot_entries.rs"]
mod slot_entries;
#[path = "support/sponsored_usage.rs"]
mod sponsored_usage;
use slot_entries::assert_booking_entries;
#[path = "support/isolation.rs"]
mod isolation;
mod support;
#[path = "support/usage_host.rs"]
mod usage_host;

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

    let pin = sponsored_usage::freeze_overage(store.clone(), &scope, "0", None).await?;
    let pricing = PgPricing::new(store.clone());
    let schedule =
        PgSchedule::new(store.clone()).with_event_destinations(vec!["billing".into()])?;
    let mut tax = rating::tax()?;
    tax.mode = TaxMode::NoneDeclared;
    tax.rate = "0".parse()?;
    tax.no_tax_reason = Some("test-exempt".into());

    let mut overage_terms = None;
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
            Some(pin.clone()),
            PriceTerms::PerUnit {
                unit_price: "2.00".parse()?,
            },
        ),
        (
            32,
            "zero-base",
            "partner",
            "partner-account",
            Purpose::RecurringCharge,
            None,
            PriceTerms::Fixed {
                amount: "0".parse()?,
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
        if usage.is_some() {
            overage_terms = Some(terms.clone());
        }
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

    let book = |revision,
                base: &EnsureOccurrence,
                overage: &EnsureOccurrence|
     -> Result<_, Box<dyn Error>> {
        Ok(BookSponsoredSlot {
            assignment_ref: "app:accounting:customer-1".into(),
            assignment_revision: DecimalId::new(revision)?,
            commercial_basis_ref: BASIS.into(),
            normalization_ref: NORMALIZATION.into(),
            base: base.clone(),
            overage: overage.clone(),
        })
    };
    let refused = schedule
        .dispatch(
            &ctx,
            "zero-overage",
            command(35, book(1, &legs[0], &legs[1])?)?,
        )
        .await
        .expect_err("zero overage");
    assert_eq!(refused.code(), ProblemCode::ValidationInvalid);
    let charged = sponsored_usage::freeze_overage(store.clone(), &scope, "300", Some(&pin)).await?;
    legs[1].usage = Some(charged.clone());
    let refused = schedule
        .dispatch(
            &ctx,
            "zero-base",
            command(36, book(1, &legs[2], &legs[1])?)?,
        )
        .await
        .expect_err("zero sponsor base");
    assert_eq!(refused.code(), ProblemCode::ValidationInvalid);
    let book = |revision| book(revision, &legs[0], &legs[1]);
    let mut invalid = book(1)?;
    invalid.overage.tax.rate = "0.2".parse()?;
    let refusal = schedule
        .dispatch(&ctx, "invalid-overage", command(27, invalid)?)
        .await
        .expect_err("invalid tax in the second leg must roll back the sponsor charge");
    assert_eq!(refusal.code(), ProblemCode::ValidationInvalid);

    let (_, second) = fixture.connect().await?;
    let peer = PgSchedule::new(second).with_event_destinations(vec!["billing".into()])?;
    let before = publication::interrupt(
        pg,
        schedule.dispatch(&ctx, "sponsored", command(24, book(1)?)?),
    )
    .await?;
    let (a, b) = tokio::join!(
        schedule.dispatch(&ctx, "sponsored", command(24, book(1)?)?),
        peer.dispatch(&ctx, "transport-retry", command(26, book(1)?)?)
    );
    let (a, b) = (a.map_err(problem)?, b.map_err(problem)?);
    let mut tx = store.begin_read(&scope).await?;
    let owner: String = sqlx::query_scalar("SELECT receipt_id FROM billium_sponsored_slot")
        .fetch_one(tx.conn())
        .await?;
    tx.commit().await?;
    let (receipt, duplicate) = if owner == a.id.as_str() {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(receipt.id.as_str(), owner);
    assert_eq!(receipt.result, duplicate.result);
    let downtime = Instant::now();
    pg.restart()?;
    let downtime = downtime.elapsed();
    let replay = schedule
        .dispatch(
            &ctx,
            if receipt.id == ledger::id(24)? {
                "sponsored"
            } else {
                "transport-retry"
            },
            command(25, book(1)?)?,
        )
        .await
        .map_err(problem)?;
    assert!(replay.replayed);
    assert_eq!((&replay.id, &replay.result), (&receipt.id, &receipt.result));
    assert_eq!(
        schedule
            .dispatch(&ctx, "reassigned", command(28, book(2)?)?)
            .await
            .expect_err("changed assignment")
            .code(),
        ProblemCode::IdempotencyConflict
    );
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

    assert_booking_entries(&store, &scope, &read, &receipt.id, &duplicate.id).await?;
    let mut next = overage_terms.ok_or("missing metered terms")?;
    let mut new_price = rating::version(PriceTerms::PerUnit {
        unit_price: "100".parse()?,
    })?;
    new_price.key = next.component.price.clone();
    new_price.key.version = DecimalId::new(2)?;
    new_price.currency = "RUB".parse()?;
    new_price.unit = "token".into();
    new_price.strategy_version = 2;
    next.component.price = new_price.key.clone();
    next.component.billing_account_ref = "later-account".into();
    next.component.customer_ref = "later-customer".into();
    pricing
        .dispatch(
            &scope,
            "later-price",
            PublishPrice {
                id: ledger::id(37)?,
                received_at: NOW.parse()?,
                price: new_price,
            },
        )
        .await
        .map_err(problem)?;
    let quote = billium_schedule::quote(&next, 0)?;
    let revised = schedule
        .dispatch(
            &ctx,
            "later-payer",
            command(
                38,
                ApplyScheduleRevision {
                    schedule_ref: legs[1].schedule_ref.clone(),
                    expected_revision: Some(DecimalId::new(1)?),
                    terms: next,
                    quote_ordinal: 0,
                    quote_digest: quote.digest,
                },
            )?,
        )
        .await
        .map_err(problem)?;
    ledger::accepted(&revised)?;
    let finance = financial::Ledger {
        store: store.clone(),
        ctx: ctx.clone(),
        at: NOW.parse()?,
    };
    let OccurrenceOutcome::Obligated { obligation_ref } = &read.overage.outcome else {
        return Err("missing original overage".into());
    };
    let account = "original-account";
    let invoice = "overage-october";
    issued_usage::issue(&finance, 39, invoice, obligation_ref).await?;
    let corrected =
        sponsored_usage::freeze_overage(store.clone(), &scope, "250", Some(&charged)).await?;
    let correction = billium_schedule::CorrectOccurrenceUsage {
        occurrence_ref: read.overage.occurrence_ref.clone(),
        expected_basis_ref: read.overage.rated_basis_ref.clone(),
        usage: corrected,
        credit_mode: Some(billium_ledger::CreditNoteMode::OpenOnly),
    };
    let (a, b) = tokio::join!(
        schedule.dispatch(&ctx, "refund-tokens", command(41, correction.clone())?),
        peer.dispatch(&ctx, "retry-tokens", command(42, correction)?)
    );
    let (a, b) = (a.map_err(problem)?, b.map_err(problem)?);
    assert_eq!(a.result, b.result);
    let history = schedule
        .execute(
            &scope,
            billium_schedule::ReadOccurrenceCorrections(read.overage.occurrence_ref.clone()),
        )
        .await
        .map_err(problem)?;
    let [credit] = history.as_slice() else {
        return Err("expected exactly one correction".into());
    };
    assert_eq!(credit.delta.gross.minor, -10);
    assert_eq!(credit.service_period, read.overage.period.service_period);
    assert!(matches!(
        credit.outcome,
        billium_schedule::CorrectionOutcome::CreditNote { .. }
    ));
    let credited = store
        .execute(
            &scope,
            billium_ledger::ReadInvoice {
                account: account.into(),
                reference: invoice.into(),
            },
        )
        .await
        .map_err(problem)?;
    assert_eq!((credited.total.minor, credited.open.minor), (60, 50));
    isolation::assert_isolated(&store, &scope, isolation::tables!["billium_sponsored_slot"])
        .await?;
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
        started.elapsed() - before - downtime < Duration::from_secs(5),
        "smoke took {:?}",
        started.elapsed()
    );
    Ok(())
}
