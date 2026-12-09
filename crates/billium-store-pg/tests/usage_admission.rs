//! PG 19 smoke for the usage command and query entry points.
#[path = "support/rating.rs"]
mod rating;
mod support;

use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::ReceiptResult;
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{PgUsage, TenantScope, UsageContext};
use billium_testkit::TestPg19;
use billium_usage::{
    AdmissionEvidence, AggregateWindow, AggregationPolicy, AttributionSnapshot, CompletenessStatus,
    FactDocument, FreezeAggregate, FreezeAggregateInput, Interval, LatePolicy, LegacyInputs,
    MetricModel, ReadAggregate, ReadCompleteness, ReadUsageFact, RecordUsageSource, ReducerVersion,
    SourceCompleteness, SourceFact, SourceFinalityContract, SourceRecord, SubmitUsage,
    UsageAttribution, UsageRounding, UsageValue, digest,
};
use serde::Deserialize;
use std::{
    error::Error,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

const LEGACY: &[u8] = include_bytes!("fixtures/usage.fact.v1.json");
const ENRICHED: &[u8] = include_bytes!("fixtures/usage.fact.v2.json");
const NOW: &str = "2026-10-17T10:00:05Z";

struct HostEvidence {
    lookups: AtomicUsize,
}

impl UsageAttribution<TenantScope> for &HostEvidence {
    async fn resolve(
        &self,
        scope: &TenantScope,
        input: SourceFact<'_>,
    ) -> Result<AdmissionEvidence, ProblemCode> {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        let FactDocument::V2(fact) =
            serde_json::from_slice(ENRICHED).map_err(|_| ProblemCode::PolicyUnknown)?
        else {
            return Err(ProblemCode::PolicyUnknown);
        };
        let (metric_version, legacy) = match input {
            SourceFact::V1(_) => (
                "v1".into(),
                Some(LegacyInputs {
                    source_digest: fact.metric_digest.clone(),
                    value: UsageValue::Decimal {
                        quantity: "1200".into(),
                    },
                    grouping: fact.grouping.clone(),
                    correction_ref: None,
                }),
            ),
            SourceFact::V2(_) => (fact.key.metric_version, None),
        };
        let period = fact.interval;
        Ok(AdmissionEvidence {
            metric_ref: fact.key.metric_ref,
            metric_version,
            unit: fact.key.unit,
            sources: vec!["tariffler".into()],
            metric_digest: fact.metric_digest,
            model: MetricModel::AdditiveSum,
            dimensions: vec!["region".into()],
            stream: fact.billable_stream,
            snapshot: AttributionSnapshot {
                seller_ref: scope.parts().2.into(),
                attribution: fact.attribution,
                mapping_ref: "mapping-1".into(),
                validity: Interval {
                    start: period.start,
                    end: period.end,
                },
                period_ref: "period-1".into(),
                period,
            },
            max_revision: None,
            legacy,
        })
    }
}

fn submission(number: u64, original: &[u8]) -> Result<SubmitUsage, Box<dyn Error>> {
    Ok(SubmitUsage {
        id: PrefixedUlid::from_parts("cmd", 0, 0, number)?,
        received_at: NOW.parse()?,
        original: original.to_vec(),
    })
}

#[derive(Deserialize)]
struct Verdict {
    result: String,
}

#[tokio::test]
async fn usage_admission_preserves_original_replays_and_conflicts() -> Result<(), Box<dyn Error>> {
    let fixture = support::Fixture::install(TestPg19::shared()?).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "usage-installation", "seller-1", "test")?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
         VALUES ('mod_01J00000000000000000000000',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'platform','accepting',1,1,1),
                ('mod_01J00000000000000000000001',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'usage','accepting',1,1,1),
                ('mod_01J00000000000000000000002',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'rating','accepting',1,2,1)",
    )
    .execute(setup.conn()).await?;
    setup.commit().await?;

    let start = Instant::now();
    let evidence = HostEvidence {
        lookups: AtomicUsize::new(0),
    };
    let usage = PgUsage::new(store.clone(), &evidence);
    let ctx = UsageContext {
        scope: scope.clone(),
        sources: vec!["tariffler".into()],
    };
    let first = usage
        .dispatch(&ctx, "first", submission(1, ENRICHED)?)
        .await
        .map_err(|p| p.title)?;
    let replay = usage
        .dispatch(&ctx, "new-courier-key", submission(2, ENRICHED)?)
        .await
        .map_err(|p| p.title)?;
    assert!(!first.replayed);
    assert!(replay.replayed);
    assert_eq!(first.body, replay.body);

    let mut changed: serde_json::Value = serde_json::from_slice(ENRICHED)?;
    changed["value"]["quantity"] = "999".into();
    changed["digest"] = digest(&changed, "digest")?.into();
    let conflict = usage
        .dispatch(
            &ctx,
            "another-key",
            submission(3, &serde_json::to_vec(&changed)?)?,
        )
        .await;
    assert_eq!(
        conflict.err(),
        Some(ProblemCode::IdempotencyConflict.into())
    );

    let read = || ReadUsageFact {
        source: "tariffler".into(),
        fact_id: "fact-1".into(),
    };
    let stored = usage
        .execute(&scope, read())
        .await
        .map_err(|p| p.title)?
        .ok_or("missing stored fact")?;
    assert_eq!(stored.original, ENRICHED);
    assert_eq!(stored.normalized.key.revision, 1);
    assert_eq!(stored.scaled_quantity, Some(12_000_000_001));
    assert_eq!(
        stored.normalized.digest,
        "sha256:f0f2a4cfb73992ded7951a2f8290cae867cca87d195f85093b7f46e8de7743ee"
    );
    assert!(
        matches!(stored.normalized.value, UsageValue::Decimal { quantity } if quantity == "12.000000001")
    );
    assert_eq!(stored.snapshot.mapping_ref, "mapping-1");
    assert_eq!(evidence.lookups.load(Ordering::Relaxed), 1);

    // A second environment keeps the legacy fixture's original identity and digest.
    let live = TenantScope::new(support::TENANT, "usage-installation", "seller-1", "live")?;
    assert!(
        usage
            .execute(&live, read())
            .await
            .map_err(|p| p.title)?
            .is_none()
    );
    let live_ctx = UsageContext {
        scope: live.clone(),
        sources: ctx.sources.clone(),
    };
    let legacy = usage
        .dispatch(&live_ctx, "", submission(4, LEGACY)?)
        .await
        .map_err(|p| p.title)?;
    let duplicate = usage
        .dispatch(&live_ctx, "", submission(5, LEGACY)?)
        .await
        .map_err(|p| p.title)?;
    assert_eq!(legacy.body.decode::<Verdict>()?.result, "accepted");
    assert_eq!(duplicate.body.decode::<Verdict>()?.result, "duplicate");
    let mut changed: serde_json::Value = serde_json::from_slice(LEGACY)?;
    changed["quantity"] = "999".into();
    changed["digest"] = digest(&changed, "digest")?.into();
    let legacy_conflict = usage
        .dispatch(
            &live_ctx,
            "",
            submission(6, &serde_json::to_vec(&changed)?)?,
        )
        .await
        .map_err(|p| p.title)?;
    assert_eq!(legacy_conflict.body.decode::<Verdict>()?.result, "conflict");
    let legacy_fact = usage
        .execute(&live, read())
        .await
        .map_err(|p| p.title)?
        .ok_or("missing legacy fact")?;
    assert_eq!(legacy_fact.original, LEGACY);
    assert_eq!(legacy_fact.scaled_quantity, Some(1_200_000_000_000));
    assert!(
        matches!(legacy_fact.normalized.value, UsageValue::Decimal { quantity } if quantity == "1200")
    );
    assert_eq!(evidence.lookups.load(Ordering::Relaxed), 2);

    let window = Interval {
        start: "2026-10-17T10:00:00Z".parse::<UtcTimestamp>()?,
        end: "2026-10-17T11:00:00Z".parse::<UtcTimestamp>()?,
    };
    let mut evidence = SourceCompleteness {
        source_ref: "tariffler".into(),
        evidence_seq: 1,
        status: CompletenessStatus::Complete,
        range_start_micros: window.start.inner().as_microsecond(),
        range_end_micros: window.end.inner().as_microsecond(),
        watermark_micros: window.end.inner().as_microsecond() + 300_000_000,
        repair_or_replay_ref: None,
        evidence_digest: String::new(),
    };
    evidence.evidence_digest = digest(&evidence, "evidenceDigest")?;
    let recorded_digest = evidence.evidence_digest.clone();
    for (number, record) in [
        (7, SourceRecord::Completeness(evidence)),
        (
            8,
            SourceRecord::Finality(SourceFinalityContract {
                contract_ref: "finality".into(),
                version: 1,
                required_sources: ctx.sources.clone(),
                late_grace_micros: 300_000_000,
                post_final_policy: LatePolicy::AcceptAdjust,
                reopen_allowed: true,
            }),
        ),
    ] {
        let receipt = usage
            .dispatch(
                &ctx,
                "",
                RecordUsageSource {
                    id: PrefixedUlid::from_parts("cmd", 0, 0, number)?,
                    received_at: NOW.parse()?,
                    record,
                },
            )
            .await
            .map_err(|p| p.title)?;
        assert!(!receipt.replayed);
    }
    let frontier = usage
        .execute(
            &scope,
            ReadCompleteness {
                contract_ref: "finality".into(),
                version: 1,
            },
        )
        .await
        .map_err(|p| p.title)?
        .ok_or("missing source frontier")?;
    assert_eq!(frontier.evidence.len(), 1);
    assert_eq!(frontier.evidence[0].evidence_digest, recorded_digest);

    let freeze = |number| -> Result<_, Box<dyn Error>> {
        Ok(FreezeAggregate {
            id: PrefixedUlid::from_parts("cmd", 0, 0, number)?,
            received_at: NOW.parse()?,
            input: FreezeAggregateInput {
                window: AggregateWindow {
                    metric_ref: "api_calls".into(),
                    metric_version: "api_calls/1".into(),
                    group: [("region".into(), "eu".into())].into(),
                    interval: window.clone(),
                },
                policy: AggregationPolicy {
                    metric_digest: stored.normalized.metric_digest.clone(),
                    unit: "call".into(),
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
                },
                expected_head_digest: None,
            },
        })
    };
    let frozen = usage
        .dispatch(&ctx, "freeze-window", freeze(9)?)
        .await
        .map_err(|p| p.title)?;
    let repeated = usage
        .dispatch(&ctx, "freeze-window", freeze(10)?)
        .await
        .map_err(|p| p.title)?;
    let same_content = usage
        .dispatch(&ctx, "freeze-window-again", freeze(11)?)
        .await
        .map_err(|p| p.title)?;
    assert!(!frozen.replayed && repeated.replayed && !same_content.replayed);
    assert_eq!(frozen.result, repeated.result);
    assert_eq!(frozen.result, same_content.result);
    let ReceiptResult::Accepted { body, .. } = frozen.result else {
        return Err("missing freeze receipt".into());
    };
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FrozenRef {
        snapshot_ref: PrefixedUlid,
        snapshot_digest: String,
    }
    let frozen: FrozenRef = body.decode()?;
    let read = || ReadAggregate {
        snapshot_ref: frozen.snapshot_ref.clone(),
    };
    let replayed = usage
        .execute(&scope, read())
        .await
        .map_err(|p| p.title)?
        .ok_or("missing snapshot")?;
    assert_eq!(replayed.content.quantity, "12.000000001");
    assert_eq!(replayed.content.members.len(), 1);
    let member = &replayed.content.members[0];
    assert_eq!(
        (
            member.source.as_str(),
            member.fact_id.as_str(),
            member.revision
        ),
        ("tariffler", "fact-1", 1)
    );
    assert_eq!(member.fact_digest, stored.normalized.digest);
    assert_eq!(replayed.snapshot_digest, frozen.snapshot_digest);
    assert_eq!(
        replayed.snapshot_digest,
        "sha256:b15bad3cbad3e2e2267e6ad92f55c00fc808c9b49ee24daf4d56daa64412a1eb"
    );
    assert_eq!(replayed.content.frontier_digest, frontier.digest);
    assert!(
        usage
            .execute(&live, read())
            .await
            .map_err(|p| p.title)?
            .is_none()
    );

    let mut tx = store.begin_read(&scope).await?;
    let audit: (i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM billium_usage_fact),
                (SELECT count(*) FROM billium_outbox_event WHERE type='usage.fact_admitted'),
                (SELECT count(*) FROM billium_idempotency_receipt WHERE command_kind='usage.fact_submit' AND outcome='accepted'),
                (SELECT count(*) FROM billium_money_commit_log),
                (SELECT count(*) FROM billium_usage_aggregate),
                (SELECT count(*) FROM billium_outbox_event WHERE type='usage.aggregate_frozen'),
                (SELECT count(*) FROM billium_idempotency_receipt WHERE command_kind='usage.aggregate.freeze.v1' AND outcome='accepted')",
    )
    .fetch_one(tx.conn())
    .await?;
    assert_eq!(audit, (1, 1, 1, 0, 1, 1, 2));
    tx.commit().await?;
    metered_rating_smoke(store, &scope, &replayed).await?;
    eprintln!("Usage smoke after fixture setup: {:?}", start.elapsed());
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "usage smoke took {:?}",
        start.elapsed()
    );
    Ok(())
}

async fn metered_rating_smoke(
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
