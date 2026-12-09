//! PHP a3910f4 CorrectionIntegrationSmokeTest::test_late_usage_reprices_full_original_period.
#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/correction_period.rs"]
mod correction_period;
#[path = "support/isolation.rs"]
mod isolation;
#[path = "support/receivables.rs"]
mod ledger_fixture;
use ledger_fixture as ledger;
#[path = "support/ledger.rs"]
mod financial;
#[path = "support/issued_usage.rs"]
mod issued_usage;
#[path = "support/publication.rs"]
mod publication;
#[expect(
    dead_code,
    reason = "The correction smoke shares price and tax fixtures"
)]
#[path = "support/rating.rs"]
mod rating;
mod support;

use std::{
    error::Error,
    time::{Duration, Instant},
};

use billium_core::{DecimalId, PrefixedUlid, ProblemCode};
use billium_ports::{CommandBus, SemanticQuery};
use billium_rating::{
    PriceTerms, PublishPrice, ReplayRating, RoundingStage, TaxMode, Tier, UsageRevision,
};
use billium_schedule::{
    ApplyScheduleRevision, Calendar, Component, CorrectOccurrenceUsage, CorrectionOutcome,
    EnsureOccurrence, FoldPolicy, Frequency, GapPolicy, Occurrence, OccurrenceCorrection, Purpose,
    QuotePeriod, ReadOccurrence, ReadOccurrenceCorrections, ScheduleCommand, ScheduleTerms,
};
use billium_store_pg::{PgPricing, PgSchedule, PgUsage, TenantScope, UsageContext};
use billium_testkit::TestPg19;
use billium_usage::{
    AggregateWindow, AggregationPolicy, CompletenessStatus, FactDocument, FreezeAggregate,
    FreezeAggregateInput, LatePolicy, RecordUsageSource, ReducerVersion, SourceCompleteness,
    SourceFinalityContract, SourceRecord, SubmitUsage, UsageRounding, digest,
};
use serde::Deserialize;

const FACT: &[u8] = include_bytes!("fixtures/usage.fact.v2.json");
const NOW: &str = "2026-11-15T00:00:00Z";

#[path = "support/usage_host.rs"]
mod usage_host;
use usage_host::Host;

fn command<C>(n: u64, input: C) -> Result<ScheduleCommand<C>, Box<dyn Error>> {
    Ok(ScheduleCommand {
        id: ledger::id(n)?,
        received_at: NOW.parse()?,
        input,
    })
}

fn submission(n: u64, fact_id: &str, quantity: &str) -> Result<SubmitUsage, Box<dyn Error>> {
    let mut fact: serde_json::Value = serde_json::from_slice(FACT)?;
    fact["factId"] = fact_id.into();
    fact["value"]["quantity"] = quantity.into();
    fact["receivedAt"] = NOW.into();
    fact["digest"] = digest(&fact, "digest")?.into();
    Ok(SubmitUsage {
        id: ledger::id(n)?,
        received_at: NOW.parse()?,
        original: serde_json::to_vec(&fact)?,
    })
}

#[tokio::test]
async fn late_usage_books_original_period_delta_once() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let started = Instant::now();
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(
        support::TENANT,
        "correction-installation",
        "seller-1",
        "test",
    )?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let ctx = ledger::context(&scope)?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
         VALUES ('mod_01J00000000000000000000002',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'rating','accepting',1,2,1),
                ('mod_01J00000000000000000000003',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'schedule','accepting',1,3,1),
                ('mod_01J00000000000000000000004',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'usage','accepting',1,1,1)",
    ).execute(setup.conn()).await?;
    setup.commit().await?;

    let FactDocument::V2(fact) = serde_json::from_slice(FACT)? else {
        return Err("missing usage fact fixture".into());
    };
    let usage = PgUsage::new(store.clone(), Host);
    let usage_ctx = UsageContext {
        scope: scope.clone(),
        sources: vec![fact.key.source.clone()],
    };
    let window = AggregateWindow {
        metric_ref: fact.key.metric_ref.clone(),
        metric_version: fact.key.metric_version.clone(),
        group: [("region".into(), "eu".into())].into(),
        interval: fact.interval.clone(),
    };
    let mut evidence = SourceCompleteness {
        source_ref: fact.key.source.clone(),
        evidence_seq: 1,
        status: CompletenessStatus::Complete,
        range_start_micros: window.interval.start.inner().as_microsecond(),
        range_end_micros: window.interval.end.inner().as_microsecond(),
        watermark_micros: window.interval.end.inner().as_microsecond() + 300_000_000,
        repair_or_replay_ref: None,
        evidence_digest: String::new(),
    };
    evidence.evidence_digest = digest(&evidence, "evidenceDigest")?;
    usage
        .dispatch(&usage_ctx, "", submission(1, "fact-1", "100")?)
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    for (n, record) in [
        (2, SourceRecord::Completeness(evidence)),
        (
            3,
            SourceRecord::Finality(SourceFinalityContract {
                contract_ref: "finality".into(),
                version: 1,
                required_sources: usage_ctx.sources.clone(),
                late_grace_micros: 300_000_000,
                post_final_policy: LatePolicy::AcceptAdjust,
                reopen_allowed: true,
            }),
        ),
    ] {
        usage
            .dispatch(
                &usage_ctx,
                "",
                RecordUsageSource {
                    id: ledger::id(n)?,
                    received_at: NOW.parse()?,
                    record,
                },
            )
            .await
            .map_err(|p| format!("{}: {p:?}", line!()))?;
    }
    let policy = AggregationPolicy {
        metric_digest: fact.metric_digest.clone(),
        unit: fact.key.unit.clone(),
        quantity_scale: 9,
        algorithm: ReducerVersion {
            id: "additive_sum".into(),
            version: 1,
        },
        gauge: None,
        time_weight_unit_seconds: None,
        rounding: UsageRounding::HalfUp,
        contract_ref: "finality".into(),
        contract_version: 1,
    };
    let freeze = |n, expected_head_digest| -> Result<_, Box<dyn Error>> {
        Ok(FreezeAggregate {
            id: ledger::id(n)?,
            received_at: NOW.parse()?,
            input: FreezeAggregateInput {
                window: window.clone(),
                policy: policy.clone(),
                expected_head_digest,
            },
        })
    };
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SnapshotPin {
        snapshot_ref: PrefixedUlid,
        snapshot_digest: String,
    }
    let pin = |receipt: &billium_platform::CommandReceipt| -> Result<_, Box<dyn Error>> {
        let SnapshotPin {
            snapshot_ref,
            snapshot_digest,
        } = ledger::accepted(receipt)?.decode()?;
        Ok(UsageRevision {
            snapshot_ref,
            snapshot_digest,
            group: window.group.clone(),
        })
    };
    let initial = usage
        .dispatch(&usage_ctx, "freeze-original", freeze(4, None)?)
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    let original_pin = pin(&initial)?;

    let pricing = PgPricing::new(store.clone());
    let schedule =
        PgSchedule::new(store.clone()).with_event_destinations(vec!["billing".into()])?;
    let (price, occurrence) =
        correction_period::book(&pricing, &schedule, &ctx, *fact, original_pin.clone()).await?;
    assert_eq!(occurrence.gross.minor, 10_000);

    usage
        .dispatch(&usage_ctx, "", submission(8, "fact-2", "50")?)
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    let frozen = usage
        .dispatch(
            &usage_ctx,
            "freeze-late",
            freeze(9, Some(original_pin.snapshot_digest))?,
        )
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    let input = CorrectOccurrenceUsage {
        occurrence_ref: occurrence.occurrence_ref.clone(),
        expected_basis_ref: occurrence.rated_basis_ref.clone(),
        usage: pin(&frozen)?,
        credit_mode: None,
    };
    correction_period::check_frozen_tax(&input)?;
    let mut replacement_price = price.clone();
    replacement_price.key.version = DecimalId::new(2)?;
    replacement_price.terms = PriceTerms::Fixed {
        amount: "999".parse()?,
    };
    pricing
        .dispatch(
            &scope,
            "new-price",
            PublishPrice {
                id: ledger::id(21)?,
                received_at: NOW.parse()?,
                price: replacement_price,
            },
        )
        .await
        .map_err(|p| p.title)?;
    let mut foreign_owner = ctx.clone();
    foreign_owner
        .session
        .as_mut()
        .ok_or("missing session")?
        .owner_session_ref = "other-owner".into();
    assert_eq!(
        schedule
            .dispatch(&foreign_owner, "wrong-owner", command(26, input.clone())?)
            .await
            .expect_err("owner fence")
            .code(),
        ProblemCode::RecoveryRequired
    );
    let mut stale = input.clone();
    stale.expected_basis_ref = PrefixedUlid::from_parts("rat", 0, 0, 999)?;
    assert_eq!(
        schedule
            .dispatch(&ctx, "stale", command(22, stale)?)
            .await
            .expect_err("stale predecessor")
            .code(),
        ProblemCode::IdempotencyConflict
    );
    let (_, second) = fixture.connect().await?;
    let peer = PgSchedule::new(second).with_event_destinations(vec!["billing".into()])?;
    let before = publication::interrupt(
        pg,
        schedule.dispatch(&ctx, "correct", command(10, input.clone())?),
    )
    .await?;
    let (applied, duplicate) = tokio::join!(
        schedule.dispatch(&ctx, "correct", command(10, input.clone())?),
        peer.dispatch(&ctx, "courier-retry", command(11, input.clone())?)
    );
    let (applied, duplicate) = (
        applied.map_err(|p| p.title)?,
        duplicate.map_err(|p| p.title)?,
    );
    assert_eq!(duplicate.result, applied.result);
    let downtime = Instant::now();
    pg.restart()?;
    let downtime = downtime.elapsed();
    let replay = schedule
        .dispatch(&ctx, "correct", command(23, input)?)
        .await
        .map_err(|p| p.title)?;
    assert!(replay.replayed);
    assert_eq!((&replay.id, &replay.result), (&applied.id, &applied.result));
    #[derive(Deserialize)]
    struct Applied {
        correction: OccurrenceCorrection,
    }
    let Applied { correction } = ledger::accepted(&applied)?.decode()?;
    assert_eq!(correction.service_period, occurrence.period.service_period);
    assert_eq!(correction.predecessor_basis_ref, occurrence.rated_basis_ref);
    assert_eq!(correction.original_basis_ref, occurrence.rated_basis_ref);
    assert_eq!(correction.correction_revision.get(), 1);
    assert_eq!(
        (
            correction.delta.net.minor,
            correction.delta.tax.minor,
            correction.delta.gross.minor
        ),
        (4_000, 0, 4_000)
    );
    let CorrectionOutcome::Obligation { obligation_ref } = &correction.outcome else {
        return Err("missing delta obligation".into());
    };
    let reference = occurrence.occurrence_ref.clone();
    let history = schedule
        .execute(&scope, ReadOccurrenceCorrections(reference.clone()))
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    assert_eq!(history.as_slice(), std::slice::from_ref(&correction));
    let (unchanged, _) = schedule
        .execute(&scope, ReadOccurrence(reference.clone()))
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?
        .ok_or("missing original occurrence")?;
    assert_eq!(unchanged, occurrence);
    let foreign = TenantScope::new(
        support::TENANT,
        "correction-installation",
        "seller-2",
        "test",
    )?;
    assert!(
        schedule
            .execute(&foreign, ReadOccurrenceCorrections(reference))
            .await
            .map_err(|p| format!("{}: {p:?}", line!()))?
            .is_empty()
    );
    let replayed = pricing
        .execute(
            &scope,
            ReplayRating {
                run_ref: correction.corrected_basis_ref.clone(),
            },
        )
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?
        .ok_or("missing corrected rating")?;
    assert_eq!(replayed.result.totals.gross.minor, 14_000);
    assert_eq!(
        replayed.basis.components[0].input.tax.mode,
        TaxMode::NoneDeclared
    );
    assert_eq!(replayed.basis.components[0].price, price);
    assert_eq!(replayed.rated_digest, correction.rated_digest);

    let mut read = store.begin_read(&scope).await?;
    let debt: (i64, String, String) = sqlx::query_as(
        "SELECT amount_due_minor,currency,basis_ref FROM billium_obligation WHERE obligation_ref=$1",
    ).bind(obligation_ref.as_str()).fetch_one(read.conn()).await?;
    assert_eq!(
        debt,
        (
            4_000,
            "USD".into(),
            format!("rating:{}", correction.corrected_basis_ref)
        )
    );
    let audit: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM billium_obligation),
                (SELECT count(*) FROM billium_outbox_event WHERE type='rating.correction.applied.v1'),
                (SELECT count(*) FROM billium_outbox_event WHERE type='obligation.created.v1')",
    ).fetch_one(read.conn()).await?;
    assert_eq!(audit, (2, 1, 2));
    read.commit().await?;
    isolation::assert_isolated(
        &store,
        &scope,
        isolation::tables!["billium_schedule_usage_correction"],
    )
    .await?;
    assert!(
        started.elapsed() - before - downtime < Duration::from_secs(5),
        "correction smoke took {:?}",
        started.elapsed()
    );
    let finance = financial::Ledger {
        store: store.clone(),
        ctx: ctx.clone(),
        at: NOW.parse()?,
    };
    issued_usage::issue(&finance, 27, "supplemental", obligation_ref).await?;
    let billium_schedule::OccurrenceOutcome::Obligated {
        obligation_ref: original,
    } = &occurrence.outcome
    else {
        return Err("missing original obligation".into());
    };
    issued_usage::issue(&finance, 40, "original", original).await?;
    let submitted = submission(8, "fact-2", "50")?;
    correction_period::revise(&usage, &usage_ctx, &submitted.original, 29, "0").await?;
    let revised = correction_period::revise(
        &usage,
        &usage_ctx,
        &submission(1, "fact-1", "100")?.original,
        42,
        "20",
    )
    .await?;
    let split = usage
        .dispatch(
            &usage_ctx,
            "split",
            freeze(43, Some(pin(&frozen)?.snapshot_digest))?,
        )
        .await
        .map_err(|p| p.title)?;
    correction_period::check_split(&finance, &schedule, &correction, pin(&split)?).await?;
    correction_period::revise(&usage, &usage_ctx, &revised, 46, "100").await?;
    let next = usage
        .dispatch(
            &usage_ctx,
            "return",
            freeze(30, Some(pin(&split)?.snapshot_digest))?,
        )
        .await
        .map_err(|p| p.title)?;
    let mut undo = CorrectOccurrenceUsage {
        occurrence_ref: occurrence.occurrence_ref.clone(),
        expected_basis_ref: correction.corrected_basis_ref.clone(),
        usage: pin(&next)?,
        credit_mode: None,
    };
    assert_eq!(
        schedule
            .dispatch(&ctx, "return", command(31, undo.clone())?)
            .await
            .expect_err("missing release policy")
            .code(),
        ProblemCode::ValidationInvalid
    );
    undo.credit_mode = Some(billium_ledger::CreditNoteMode::ReverseAllocations);
    let returned = schedule
        .dispatch(&ctx, "return", command(32, undo.clone())?)
        .await
        .map_err(|p| p.title)?;
    let Applied { correction: credit } = ledger::accepted(&returned)?.decode()?;
    assert_eq!(
        (
            credit.delta.net.minor,
            credit.delta.tax.minor,
            credit.delta.gross.minor
        ),
        (-4000, 0, -4000)
    );
    assert_eq!(credit.original_basis_ref, occurrence.rated_basis_ref);
    assert_eq!(credit.predecessor_basis_ref, correction.corrected_basis_ref);
    assert_eq!(credit.service_period, occurrence.period.service_period);
    assert!(matches!(
        credit.outcome,
        CorrectionOutcome::CreditNote { .. }
    ));
    for (n, key) in [(33, "return"), (34, "return-alias")] {
        let retry = schedule
            .dispatch(&ctx, key, command(n, undo.clone())?)
            .await
            .map_err(|p| p.title)?;
        assert_eq!(retry.result, returned.result);
    }
    assert_eq!(
        correction_period::balances(&finance).await?,
        [(10000, 6000), (4000, 4000)]
    );
    let history = schedule
        .execute(&scope, ReadOccurrenceCorrections(occurrence.occurrence_ref))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(history, [correction, credit]);
    Ok(())
}
