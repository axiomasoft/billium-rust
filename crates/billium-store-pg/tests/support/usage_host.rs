use super::{Error, FACT, NOW, SubmitUsage, digest, ledger};
use billium_core::ProblemCode;
use billium_store_pg::TenantScope;
use billium_usage::{
    AdmissionEvidence, AttributionSnapshot, MetricModel, SourceFact, UsageAttribution,
};
pub(super) struct Host;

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

pub(super) fn submission(
    n: u64,
    fact_id: &str,
    quantity: &str,
) -> Result<SubmitUsage, Box<dyn Error>> {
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
