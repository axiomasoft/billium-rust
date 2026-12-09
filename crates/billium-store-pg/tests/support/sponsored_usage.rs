use std::error::Error;

use billium_core::{PrefixedUlid, ProblemCode};
use billium_ports::CommandBus;
use billium_rating::UsageRevision;
use billium_store_pg::{PgStore, PgUsage, TenantScope, UsageContext};

use super::{BASIS, NORMALIZATION, NOW, ledger, problem};

use billium_usage::{
    AdmissionEvidence, AggregateWindow, AggregationPolicy, AttributionSnapshot, CompletenessStatus,
    FactDocument, FreezeAggregate, FreezeAggregateInput, LatePolicy, MetricModel,
    RecordUsageSource, ReducerVersion, SourceCompleteness, SourceFact, SourceFinalityContract,
    SourceRecord, SubmitUsage, UsageAttribution, UsageRounding, digest,
};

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

pub(super) async fn freeze_overage(
    store: PgStore,
    scope: &TenantScope,
) -> Result<UsageRevision, Box<dyn Error>> {
    let mut raw: serde_json::Value =
        serde_json::from_slice(include_bytes!("../fixtures/usage.fact.v2.json"))?;
    raw["factId"] = "overage:basis:ai:2026-10:october-2026".into();
    raw["metricRef"] = "ai_tokens".into();
    raw["metricVersion"] = "ai_tokens/1".into();
    raw["unit"] = "token".into();
    raw["value"]["quantity"] = "300".into();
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
    usage
        .dispatch(
            &ctx,
            "",
            SubmitUsage {
                id: ledger::id(10)?,
                received_at,
                original: serde_json::to_vec(&raw)?,
            },
        )
        .await
        .map_err(problem)?;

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

    let group = std::collections::BTreeMap::from([("region".into(), "eu".into())]);
    let receipt = usage
        .dispatch(
            &ctx,
            "freeze",
            FreezeAggregate {
                id: ledger::id(13)?,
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
                    expected_head_digest: None,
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
