use std::error::Error;

use billium_core::{PrefixedUlid, ProblemCode};
use billium_ports::{CommandBus, SemanticQuery};
use billium_rating::UsageRevision;
use billium_store_pg::{PgStore, PgUsage, TenantScope, UsageContext};

use super::{BASIS, NORMALIZATION, NOW, ledger, problem};

use billium_usage::{
    AggregateWindow, AggregationPolicy, CompletenessStatus, FactDocument, FreezeAggregate,
    FreezeAggregateInput, LatePolicy, RecordUsageSource, ReducerVersion, SourceCompleteness,
    SourceFinalityContract, SourceRecord, SubmitUsage, UsageRounding, digest,
};

use super::usage_host::Host;

pub(super) async fn freeze_overage(
    store: PgStore,
    scope: &TenantScope,
    quantity: &str,
    prior: Option<&UsageRevision>,
) -> Result<UsageRevision, Box<dyn Error>> {
    let mut raw: serde_json::Value =
        serde_json::from_slice(include_bytes!("../fixtures/usage.fact.v2.json"))?;
    raw["factId"] = "overage:basis:ai:2026-10:october-2026".into();
    raw["metricRef"] = "ai_tokens".into();
    raw["metricVersion"] = "ai_tokens/1".into();
    raw["unit"] = "token".into();
    raw["value"]["quantity"] = quantity.into();
    raw["billableStream"]["commercialBasisRef"] = BASIS.into();
    raw["billableStream"]["normalizationRef"] = NORMALIZATION.into();
    raw["digest"] = digest(&raw, "digest")?.into();
    let FactDocument::V2(fact) = serde_json::from_value(raw.clone())? else {
        return Err("missing usage fact v2".into());
    };

    let usage = PgUsage::new(store, Host);
    let ctx = UsageContext {
        scope: scope.clone(),
        sources: vec![fact.key.source.clone()],
    };
    let received_at = NOW.parse()?;
    let n = if prior.is_some() {
        let previous = usage
            .execute(
                scope,
                billium_usage::ReadUsageFact {
                    source: fact.key.source.clone(),
                    fact_id: fact.key.fact_id.clone(),
                },
            )
            .await
            .map_err(problem)?
            .ok_or("missing prior overage")?
            .normalized;
        raw["revision"] = (previous.key.revision + 1).into();
        raw["correction"] = serde_json::json!({"correctionRef":format!("correct-{}",previous.key.revision),
            "supersedesRevision":previous.key.revision,"originalFactDigest":previous.digest});
        raw["digest"] = digest(&raw, "digest")?.into();
        200 + u64::try_from(previous.key.revision)? * 10
    } else {
        for (index, (quantity, expected)) in [
            ("0.000000000", Some(0_i128)),
            (
                "999999999999999999999999.000000000",
                Some(999_999_999_999_999_999_999_999_000_000_000),
            ),
            ("1000000000000000000000000", None),
            ("1.000000001", None),
            ("1.0000000000", None),
            ("-1", None),
        ]
        .into_iter()
        .enumerate()
        {
            let mut sample = raw.clone();
            let fact_id = format!("bc-env-45-{index}");
            sample["factId"] = fact_id.clone().into();
            sample["value"]["quantity"] = quantity.into();
            // Keep the edge vectors in another metric group, outside the booking window's group.
            sample["grouping"][0]["value"] = "quantity-edges".into();
            sample["digest"] = digest(&sample, "digest")?.into();
            let result = usage
                .dispatch(
                    &ctx,
                    "",
                    SubmitUsage {
                        id: ledger::id(100 + u64::try_from(index)?)?,
                        received_at,
                        original: serde_json::to_vec(&sample)?,
                    },
                )
                .await;
            let stored = billium_ports::SemanticQuery::execute(
                &usage,
                scope,
                billium_usage::ReadUsageFact {
                    source: fact.key.source.clone(),
                    fact_id,
                },
            )
            .await
            .map_err(problem)?;
            match expected {
                Some(scaled) => {
                    result.map_err(problem)?;
                    assert_eq!(
                        stored.ok_or("missing admitted token fact")?.scaled_quantity,
                        Some(scaled)
                    );
                }
                None => {
                    assert_eq!(
                        result.err(),
                        Some(ProblemCode::ValidationInvalid.into()),
                        "{quantity}"
                    );
                    assert!(stored.is_none());
                }
            }
        }
        let start = fact.interval.start.inner().as_microsecond();
        let end = fact.interval.end.inner().as_microsecond();
        let mut complete = SourceCompleteness {
            source_ref: fact.key.source.clone(),
            evidence_seq: 10,
            status: CompletenessStatus::Complete,
            range_start_micros: start,
            range_end_micros: end,
            watermark_micros: end,
            repair_or_replay_ref: None,
            evidence_digest: String::new(),
        };
        complete.evidence_digest = digest(&complete, "evidenceDigest")?;
        for (number, record) in [
            (11, SourceRecord::Completeness(complete)),
            (
                12,
                SourceRecord::Finality(SourceFinalityContract {
                    contract_ref: "source-finality".into(),
                    version: 1,
                    required_sources: ctx.sources.clone(),
                    late_grace_micros: 0,
                    post_final_policy: LatePolicy::AcceptAdjust,
                    reopen_allowed: true,
                }),
            ),
        ] {
            usage
                .dispatch(
                    &ctx,
                    "",
                    RecordUsageSource {
                        id: ledger::id(number)?,
                        received_at,
                        record,
                    },
                )
                .await
                .map_err(problem)?;
        }

        10
    };
    usage
        .dispatch(
            &ctx,
            "",
            SubmitUsage {
                id: ledger::id(n)?,
                received_at,
                original: serde_json::to_vec(&raw)?,
            },
        )
        .await
        .map_err(problem)?;

    let group = std::collections::BTreeMap::from([("region".into(), "eu".into())]);
    let receipt = usage
        .dispatch(
            &ctx,
            &format!("freeze-{n}"),
            FreezeAggregate {
                id: ledger::id(n + 3)?,
                received_at,
                input: FreezeAggregateInput {
                    window: AggregateWindow {
                        metric_ref: fact.key.metric_ref,
                        metric_version: fact.key.metric_version,
                        group: group.clone(),
                        interval: fact.interval,
                    },
                    policy: AggregationPolicy {
                        metric_digest: fact.metric_digest,
                        unit: "token".into(),
                        quantity_scale: 9,
                        algorithm: ReducerVersion {
                            id: "additive_sum".into(),
                            version: 1,
                        },
                        gauge: None,
                        time_weight_unit_seconds: None,
                        rounding: UsageRounding::HalfUp,
                        contract_ref: "source-finality".into(),
                        contract_version: 1,
                    },
                    expected_head_digest: prior.map(|pin| pin.snapshot_digest.clone()),
                },
            },
        )
        .await
        .map_err(problem)?;
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SnapshotPin {
        snapshot_ref: PrefixedUlid,
        snapshot_digest: String,
    }
    let SnapshotPin {
        snapshot_ref,
        snapshot_digest,
    } = ledger::accepted(&receipt)?.decode()?;
    Ok(UsageRevision {
        snapshot_ref,
        snapshot_digest,
        group,
    })
}
