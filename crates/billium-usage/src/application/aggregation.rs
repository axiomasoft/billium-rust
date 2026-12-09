use billium_core::ProblemCode;
use std::collections::{BTreeMap, BTreeSet};

use super::{MetricReducerRegistry, valid_digest};
use crate::{
    AggregateContent, AggregateMember, AggregateWindow, AggregationPolicy, CompletenessFrontier,
    CompletenessStatus, FactV2, digest, domain::micros,
};

/// Calculate canonical snapshot content from admitted revisions and pinned completeness.
///
/// The same entry point replays a snapshot from exactly its stored member revisions.
pub fn aggregate_content(
    registry: &MetricReducerRegistry,
    scope: (&str, &str),
    window: AggregateWindow,
    policy: AggregationPolicy,
    frontier: &CompletenessFrontier,
    revisions: &[FactV2],
) -> Result<AggregateContent, ProblemCode> {
    window.validate()?;
    MetricReducerRegistry::validate(&policy)?;
    let reducer = registry.resolve(&policy.algorithm)?;
    let contract = &frontier.contract;
    if contract.contract_ref != policy.contract_ref
        || contract.version != policy.contract_version
        || !valid_digest(&policy.metric_digest)
        || !billium_platform::valid_reference(&policy.unit)
    {
        return Err(ProblemCode::PolicyUnknown);
    }
    let start = micros(window.interval.start);
    let end = micros(window.interval.end);
    qualify(frontier, start, end)?;

    let mut latest = BTreeMap::<_, &FactV2>::new();
    for fact in revisions {
        let key = &fact.key;
        if key.seller_ref != scope.0
            || key.metric_ref != window.metric_ref
            || key.metric_version != window.metric_version
            || fact.grouping.len() != window.group.len()
            || !fact
                .grouping
                .iter()
                .all(|d| window.group.get(&d.name) == Some(&d.value))
        {
            continue;
        }
        let current = latest.entry((&key.source, &key.fact_id)).or_insert(fact);
        if key.revision == current.key.revision && fact.digest != current.digest {
            return Err(ProblemCode::UsageConflict);
        }
        if key.revision > current.key.revision {
            *current = fact;
        }
    }

    let mut members = Vec::new();
    let mut carry = None;
    for fact in latest.into_values() {
        let at = micros(fact.event_at);
        if at >= end {
            continue;
        }
        if at >= start {
            members.push(fact);
        } else if let Some(gauge) = &policy.gauge
            && gauge.carry_forward
            && gauge
                .max_carry_seconds
                .is_none_or(|max| start - at <= i64::from(max) * 1_000_000)
            && carry.is_none_or(|prior: &FactV2| {
                (at, &fact.key.source, &fact.key.fact_id)
                    > (
                        micros(prior.event_at),
                        &prior.key.source,
                        &prior.key.fact_id,
                    )
            })
        {
            carry = Some(fact);
        }
    }
    members.extend(carry);
    if members.iter().any(|fact| {
        fact.metric_digest != policy.metric_digest
            || fact.key.unit != policy.unit
            || !contract.required_sources.contains(&fact.key.source)
    }) {
        return Err(ProblemCode::PolicyUnknown);
    }
    if policy.gauge.is_some() {
        members.sort_unstable_by(|a, b| {
            (micros(a.event_at), &a.key.source, &a.key.fact_id).cmp(&(
                micros(b.event_at),
                &b.key.source,
                &b.key.fact_id,
            ))
        });
    }
    let reduction = reducer.reduce(&policy, &window, &members)?;
    let quantity = fixed_decimal(reduction.unscaled, policy.quantity_scale)?;
    members.sort_unstable_by(|a, b| {
        (&a.key.source, &a.key.fact_id).cmp(&(&b.key.source, &b.key.fact_id))
    });
    Ok(AggregateContent {
        seller_ref: scope.0.into(),
        environment: scope.1.into(),
        window,
        policy,
        quantity,
        members: members
            .into_iter()
            .map(|fact| AggregateMember {
                source: fact.key.source.clone(),
                fact_id: fact.key.fact_id.clone(),
                revision: fact.key.revision,
                fact_digest: fact.digest.clone(),
            })
            .collect(),
        member_set_digest: reduction.member_set_digest,
        frontier_digest: frontier.digest.clone(),
    })
}

fn qualify(frontier: &CompletenessFrontier, start: i64, end: i64) -> Result<(), ProblemCode> {
    let contract = &frontier.contract;
    let threshold = end
        .checked_add(contract.late_grace_micros)
        .ok_or(ProblemCode::PolicyUnknown)?;
    if contract.required_sources.is_empty()
        || contract.late_grace_micros < 0
        || frontier.digest != digest(&frontier.evidence, "digest")?
    {
        return Err(ProblemCode::PolicyUnknown);
    }
    for source in &contract.required_sources {
        let mut rows = BTreeMap::new();
        let mut boundaries = BTreeSet::from([start, end]);
        let mut watermark = i64::MIN;
        for row in &frontier.evidence {
            if &row.source_ref != source
                || row.range_start_micros >= end
                || row.range_end_micros <= start
            {
                continue;
            }
            if let Some(prior) = rows.insert(row.evidence_seq, row)
                && prior.evidence_digest != row.evidence_digest
            {
                return Err(ProblemCode::UsageConflict);
            }
            boundaries.insert(start.max(row.range_start_micros));
            boundaries.insert(end.min(row.range_end_micros));
            if row.status == CompletenessStatus::Complete {
                watermark = watermark.max(row.watermark_micros);
            }
        }
        let covered = boundaries
            .iter()
            .zip(boundaries.iter().skip(1))
            .all(|(&a, &b)| {
                rows.values()
                    .rev()
                    .find(|row| row.range_start_micros <= a && row.range_end_micros >= b)
                    .is_some_and(|row| row.status == CompletenessStatus::Complete)
            });
        if watermark < threshold || !covered {
            return Err(ProblemCode::UsageConflict);
        }
    }
    Ok(())
}

fn fixed_decimal(value: i128, scale: u8) -> Result<String, ProblemCode> {
    let scale = usize::from(scale);
    let digits = format!("{:0width$}", value.unsigned_abs(), width = scale + 1);
    let (whole, fraction) = digits.split_at(digits.len() - scale);
    if whole.len() > 26 {
        return Err(ProblemCode::ValidationInvalid);
    }
    let sign = if value.is_negative() { "-" } else { "" };
    Ok(if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    })
}
