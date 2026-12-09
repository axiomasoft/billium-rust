//! PHP a3910f4 CorrectionIntegrationSmokeTest::test_late_usage_reprices_full_original_period.
#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/receivables.rs"]
mod ledger;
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
    AdmissionEvidence, AggregateWindow, AggregationPolicy, AttributionSnapshot, CompletenessStatus,
    FactDocument, FreezeAggregate, FreezeAggregateInput, LatePolicy, MetricModel,
    RecordUsageSource, ReducerVersion, SourceCompleteness, SourceFact, SourceFinalityContract,
    SourceRecord, SubmitUsage, UsageAttribution, UsageRounding, digest,
};
use serde::Deserialize;

const FACT: &[u8] = include_bytes!("fixtures/usage.fact.v2.json");
const NOW: &str = "2026-11-15T00:00:00Z";

struct Host;

impl UsageAttribution<TenantScope> for Host {
    async fn resolve(
        &self,
        scope: &TenantScope,
        input: SourceFact<'_>,
    ) -> Result<AdmissionEvidence, ProblemCode> {
        let SourceFact::V2(fact) = input else {
            return Err(ProblemCode::PolicyUnknown);
        };
        Ok(AdmissionEvidence {
            metric_ref: fact.key.metric_ref.clone(),
            metric_version: fact.key.metric_version.clone(),
            unit: fact.key.unit.clone(),
            sources: vec!["tariffler".into()],
            metric_digest: fact.metric_digest.clone(),
            model: MetricModel::AdditiveSum,
            dimensions: vec!["region".into()],
            stream: fact.billable_stream.clone(),
            snapshot: AttributionSnapshot {
                seller_ref: scope.parts().2.into(),
                attribution: fact.attribution.clone(),
                mapping_ref: "mapping-1".into(),
                validity: fact.interval.clone(),
                period_ref: "october-2026".into(),
                period: fact.interval.clone(),
            },
            max_revision: None,
            legacy: None,
        })
    }
}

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
    let mut price = rating::version(PriceTerms::TieredGraduated {
        tiers: vec![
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
        ],
    })?;
    price.quantity_rules.scale = 9;
    pricing
        .dispatch(
            &scope,
            "price",
            PublishPrice {
                id: ledger::id(5)?,
                received_at: NOW.parse()?,
                price: price.clone(),
            },
        )
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;

    let terms = ScheduleTerms {
        component: Component {
            component_ref: fact.attribution.component_ref,
            agreement_ref: fact.attribution.agreement_ref,
            customer_ref: fact.attribution.customer_ref,
            billing_account_ref: fact.attribution.billing_account_ref,
            price: price.key.clone(),
        },
        purpose: Purpose::UsageSettlement,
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
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    let schedule_ref = PrefixedUlid::from_parts("sch", 0, 0, 6)?;
    let registered = schedule
        .dispatch(
            &ctx,
            "register",
            command(
                6,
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
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    ledger::accepted(&registered)?;

    let mut tax = rating::tax()?;
    tax.mode = TaxMode::NoneDeclared;
    tax.rate = "0".parse()?;
    tax.no_tax_reason = Some("test-exempt".into());
    #[derive(Deserialize)]
    struct Ensured {
        occurrence: Occurrence,
    }
    let booked = schedule
        .dispatch(
            &ctx,
            "book",
            command(
                7,
                EnsureOccurrence {
                    schedule_ref,
                    schedule_revision: DecimalId::new(1)?,
                    ordinal: 0,
                    tax,
                    rounding_stage: RoundingStage::AfterTax,
                    usage: Some(original_pin.clone()),
                    commitment_basis: None,
                    due_policy: None,
                    no_charge: None,
                },
            )?,
        )
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    let Ensured { occurrence } = ledger::accepted(&booked)?.decode()?;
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
    let applied = schedule
        .dispatch(&ctx, "correct", command(10, input.clone())?)
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    let duplicate = schedule
        .dispatch(&ctx, "courier-retry", command(11, input)?)
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    assert_eq!(duplicate.result, applied.result);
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
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "correction smoke took {:?}",
        started.elapsed()
    );
    Ok(())
}
