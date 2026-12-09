//! PHP a3910f4 annual booking and explicitly approved zero charge through PG 19.
#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/receivables.rs"]
mod ledger_fixture;
#[expect(
    dead_code,
    reason = "The schedule smoke uses shared price and tax fixtures"
)]
#[path = "support/rating.rs"]
mod rating;
mod support;

use std::error::Error;
use std::time::{Duration, Instant};

use billium_core::{DecimalId, PrefixedUlid, scan_json_strict};
use billium_ports::{CommandBus, SemanticQuery};
use billium_rating::{PriceTerms, PublishPrice, RoundingStage};
use billium_schedule::{
    AmendmentKind, ApplyScheduleRevision, Calendar, Component, EnsureOccurrence, FoldPolicy,
    Frequency, GapPolicy, NoChargeApproval, NoChargeReason, Occurrence, OccurrenceOutcome, Purpose,
    QuotePeriod, ReadOccurrence, ScheduleCommand, ScheduleTerms,
};
use billium_store_pg::{PgPricing, PgSchedule, TenantScope};
use billium_testkit::TestPg19;
use ledger_fixture::{accepted, context, id};
use serde::Deserialize;

#[derive(Deserialize)]
struct Ensured {
    occurrence: Occurrence,
    created: bool,
}

fn command<C>(number: u64, input: C) -> Result<ScheduleCommand<C>, Box<dyn Error>> {
    Ok(ScheduleCommand {
        id: id(number)?,
        received_at: "2026-12-01T00:00:00Z".parse()?,
        input,
    })
}

#[tokio::test]
async fn recurring_period_books_once_and_approved_zero_keeps_its_receipt()
-> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let started = Instant::now();
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "schedule-installation", "seller-1", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let ctx = context(&scope)?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
         VALUES ('mod_01J00000000000000000000002',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'rating','accepting',1,2,1),
                ('mod_01J00000000000000000000003',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'schedule','accepting',1,3,1)",
    )
    .execute(setup.conn())
    .await?;
    setup.commit().await?;

    let pricing = PgPricing::new(store.clone());
    let schedule =
        PgSchedule::new(store.clone()).with_event_destinations(vec!["billing".into()])?;
    for (n, component, amount, gross, approval) in [
        (10, "component-a", "120.00", 14_400, None),
        (
            20,
            "component-zero",
            "0.00",
            0,
            Some(NoChargeApproval {
                reason: NoChargeReason::ApprovedZeroPrice,
                approval_ref: "approved-trial".into(),
                approval_digest: format!("sha256:{}", "a".repeat(64)),
            }),
        ),
    ] {
        let mut price = rating::version(PriceTerms::Fixed {
            amount: amount.parse()?,
        })?;
        price.key.price_ref = component.into();
        pricing
            .dispatch(
                &scope,
                component,
                PublishPrice {
                    id: id(n)?,
                    received_at: "2026-12-01T00:00:00Z".parse()?,
                    price: price.clone(),
                },
            )
            .await
            .map_err(|p| p.title)?;
        let terms = ScheduleTerms {
            component: Component {
                component_ref: component.into(),
                agreement_ref: "agreement-a".into(),
                customer_ref: "customer-a".into(),
                billing_account_ref: "account-a".into(),
                price: price.key,
            },
            purpose: Purpose::RecurringCharge,
            calendar: Calendar {
                anchor_local: "2024-01-01T00:00:00".parse()?,
                timezone: "Etc/UTC".into(),
                frequency: Frequency::Year,
                interval_count: 1,
                end_of_month: false,
                dst_fold_policy: FoldPolicy::EarlierOffset,
                dst_gap_policy: GapPolicy::ShiftForward,
                cutoff_seconds: 0,
            },
        };
        let quoted = schedule
            .execute(
                &scope,
                QuotePeriod {
                    terms: terms.clone(),
                    ordinal: 0,
                },
            )
            .await
            .map_err(|p| p.title)?;
        let schedule_ref = PrefixedUlid::from_parts("sch", 0, 0, n)?;
        let applied = schedule
            .dispatch(
                &ctx,
                component,
                command(
                    n + 1,
                    ApplyScheduleRevision {
                        schedule_ref: schedule_ref.clone(),
                        expected_revision: None,
                        terms: terms.clone(),
                        quote_ordinal: 0,
                        quote_digest: quoted.digest,
                    },
                )?,
            )
            .await
            .map_err(|p| p.title)?;
        accepted(&applied)?;

        let mut tax = rating::tax()?;
        tax.effective_date = "2024-01-01".parse()?;
        tax.tax_point = "2024-01-01T00:00:00Z".parse()?;
        let mut input = EnsureOccurrence {
            schedule_ref: schedule_ref.clone(),
            schedule_revision: DecimalId::new(1)?,
            ordinal: 0,
            tax,
            rounding_stage: RoundingStage::AfterTax,
            usage: None,
            commitment_basis: None,
            due_policy: None,
            no_charge: approval,
        };
        let first = schedule
            .dispatch(&ctx, component, command(n + 2, input.clone())?)
            .await
            .map_err(|p| p.title)?;
        let replay = schedule
            .dispatch(&ctx, component, command(n + 3, input.clone())?)
            .await
            .map_err(|p| p.title)?;
        assert!(replay.replayed);
        assert_eq!(
            (first.id.clone(), &first.result),
            (replay.id, &replay.result)
        );
        let original: Ensured = accepted(&first)?.decode()?;
        assert!(original.created);
        assert_eq!(
            (
                original.occurrence.gross.minor,
                original.occurrence.gross.currency.as_str()
            ),
            (gross, "USD")
        );
        assert_eq!(
            original.occurrence.period.service_period.start.to_string(),
            "2024-01-01T00:00:00Z"
        );
        assert_eq!(
            original.occurrence.period.service_period.end.to_string(),
            "2025-01-01T00:00:00Z"
        );
        assert_eq!(
            matches!(
                original.occurrence.outcome,
                OccurrenceOutcome::NoCharge { .. }
            ),
            gross == 0
        );

        let confirmed = schedule
            .execute(
                &scope,
                QuotePeriod {
                    terms: terms.clone(),
                    ordinal: 0,
                },
            )
            .await
            .map_err(|p| p.title)?;
        let applied = schedule
            .dispatch(
                &ctx,
                &format!("{component}-revision"),
                command(
                    n + 4,
                    ApplyScheduleRevision {
                        schedule_ref,
                        expected_revision: Some(input.schedule_revision),
                        terms,
                        quote_ordinal: 0,
                        quote_digest: confirmed.digest,
                    },
                )?,
            )
            .await
            .map_err(|p| p.title)?;
        accepted(&applied)?;
        input.schedule_revision = DecimalId::new(2)?;
        let duplicate = schedule
            .dispatch(&ctx, &format!("{component}-second"), command(n + 5, input)?)
            .await
            .map_err(|p| p.title)?;
        let duplicate: Ensured = accepted(&duplicate)?.decode()?;
        assert!(!duplicate.created);
        assert_eq!(original.occurrence, duplicate.occurrence);
        let reference = original.occurrence.occurrence_ref.clone();
        let (stored, amendments) = schedule
            .execute(&scope, ReadOccurrence(reference.clone()))
            .await
            .map_err(|p| p.title)?
            .ok_or("missing persisted occurrence")?;
        assert_eq!(stored, original.occurrence);
        assert_eq!(amendments.len(), 1);
        assert_eq!(amendments[0].kind, AmendmentKind::RevisionConfirmed);
        let foreign =
            TenantScope::new(support::TENANT, "schedule-installation", "seller-2", "test")?;
        assert!(
            schedule
                .execute(&foreign, ReadOccurrence(reference))
                .await
                .map_err(|p| p.title)?
                .is_none()
        );
    }

    let mut read = store.begin_read(&scope).await?;
    let counts: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM billium_schedule_occurrence),
                (SELECT count(*) FROM billium_rating_run),
                (SELECT count(*) FROM billium_idempotency_receipt WHERE command_kind='occurrence.ensure.v2'),
                (SELECT count(*) FROM billium_outbox_event WHERE type='schedule.occurrence.ensured.v1'),
                (SELECT count(*) FROM billium_obligation)",
    ).fetch_one(read.conn()).await?;
    assert_eq!(counts, (2, 2, 4, 2, 1));
    let obligation: (i64, String, String) =
        sqlx::query_as("SELECT amount_due_minor,currency,basis_ref FROM billium_obligation")
            .fetch_one(read.conn())
            .await?;
    assert_eq!(
        obligation,
        (
            14_400,
            "USD".into(),
            format!("rating:{}", PrefixedUlid::from_parts("rat", 0, 0, 12)?)
        )
    );
    let (receipt, published): (String, String) = sqlx::query_as(
        "SELECT o.no_charge_receipt,e.payload FROM billium_schedule_occurrence o
         JOIN billium_outbox_event e USING (receipt_id)
         WHERE e.type='occurrence.no_charge.v1'",
    )
    .fetch_one(read.conn())
    .await?;
    assert_eq!(receipt, published);
    let envelope = scan_json_strict(receipt.as_bytes())?;
    let canonical_digest = envelope.envelope_digest("digest")?;
    let value: serde_json::Value = envelope.decode()?;
    assert_eq!(value["digest"], canonical_digest);
    assert_eq!(value["reason"], "approved_zero_price");
    assert_eq!(value["result"], "no_charge");
    read.commit().await?;
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "schedule smoke took {:?}",
        started.elapsed()
    );
    Ok(())
}
