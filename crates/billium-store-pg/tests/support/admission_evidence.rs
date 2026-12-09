use super::*;

pub(super) struct HostEvidence {
    pub(super) lookups: AtomicUsize,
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
