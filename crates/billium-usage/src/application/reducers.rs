use billium_core::ProblemCode;
use std::collections::{BTreeMap, BTreeSet};

use crate::{
    AggregateWindow, AggregationPolicy, FactV2, MetricReducer, MetricReduction, ReducerVersion,
    UsageValue, digest, domain::micros,
};

const ADDITIVE: &str = "additive_sum";
const DISTINCT: &str = "distinct_exact_union";
const LATEST: &str = "gauge_latest_as_of";
const MAX: &str = "gauge_max";
const WEIGHTED: &str = "gauge_time_weighted";

/// Version-addressed reducer registry. Installing new versions retains built-in v1.
pub struct MetricReducerRegistry {
    reducers: BTreeMap<ReducerVersion, Box<dyn MetricReducer>>,
}

impl Default for MetricReducerRegistry {
    fn default() -> Self {
        Self {
            reducers: [ADDITIVE, DISTINCT, LATEST, MAX, WEIGHTED]
                .into_iter()
                .map(|id| {
                    let reducer = Builtin(id);
                    (
                        reducer.version(),
                        Box::new(reducer) as Box<dyn MetricReducer>,
                    )
                })
                .collect(),
        }
    }
}

impl MetricReducerRegistry {
    /// Install a new reducer version without replacing an existing implementation.
    pub fn register(&mut self, reducer: impl MetricReducer + 'static) -> Result<(), ProblemCode> {
        let version = reducer.version();
        if version.version == 0 || !billium_platform::valid_reference(&version.id) {
            return Err(ProblemCode::PolicyUnknown);
        }
        let std::collections::btree_map::Entry::Vacant(slot) = self.reducers.entry(version) else {
            return Err(ProblemCode::UsageConflict);
        };
        slot.insert(Box::new(reducer));
        Ok(())
    }

    /// Resolve exactly the pinned algorithm or reject an unsupported version.
    pub fn resolve(&self, version: &ReducerVersion) -> Result<&dyn MetricReducer, ProblemCode> {
        self.reducers
            .get(version)
            .map(Box::as_ref)
            .ok_or(ProblemCode::PolicyUnknown)
    }

    pub(super) fn validate(policy: &AggregationPolicy) -> Result<(), ProblemCode> {
        let id = policy.algorithm.id.as_str();
        if policy.quantity_scale > 12
            || (matches!(id, LATEST | MAX | WEIGHTED) != policy.gauge.is_some())
            || ((id == WEIGHTED) != policy.time_weight_unit_seconds.is_some())
            || policy.time_weight_unit_seconds == Some(0)
            || (id == DISTINCT && policy.quantity_scale != 0)
        {
            return Err(ProblemCode::PolicyUnknown);
        }
        Ok(())
    }
}

struct Builtin(&'static str);

impl MetricReducer for Builtin {
    fn version(&self) -> ReducerVersion {
        ReducerVersion {
            id: self.0.into(),
            version: 1,
        }
    }

    fn reduce(
        &self,
        policy: &AggregationPolicy,
        window: &AggregateWindow,
        members: &[&FactV2],
    ) -> Result<MetricReduction, ProblemCode> {
        if self.0 == DISTINCT {
            return distinct(members.iter().map(|fact| &fact.value));
        }
        let samples = members.iter().map(|fact| {
            if self.0 != ADDITIVE && !matches!(fact.value, UsageValue::Decimal { .. }) {
                return Err(ProblemCode::PolicyUnknown);
            }
            Ok((
                micros(fact.event_at),
                quantity(fact, policy.quantity_scale)?,
            ))
        });
        let unscaled = if self.0 == ADDITIVE {
            samples.into_iter().try_fold(0i128, |sum, sample| {
                sum.checked_add(sample?.1)
                    .ok_or(ProblemCode::ValidationInvalid)
            })?
        } else {
            gauge(
                self.0,
                policy,
                window,
                &samples.collect::<Result<Vec<_>, _>>()?,
            )?
        };
        Ok(MetricReduction {
            unscaled,
            member_set_digest: None,
        })
    }
}

fn quantity(fact: &FactV2, scale: u8) -> Result<i128, ProblemCode> {
    let value = fact.scaled_quantity()?.ok_or(ProblemCode::PolicyUnknown)?;
    if scale >= 9 {
        return value
            .checked_mul(10i128.pow(u32::from(scale - 9)))
            .ok_or(ProblemCode::ValidationInvalid);
    }
    let factor = 10i128.pow(u32::from(9 - scale));
    if value % factor != 0 {
        return Err(ProblemCode::ValidationInvalid);
    }
    Ok(value / factor)
}

fn distinct<'a>(
    values: impl IntoIterator<Item = &'a UsageValue>,
) -> Result<MetricReduction, ProblemCode> {
    let mut union = BTreeSet::new();
    for value in values {
        let UsageValue::Members { members } = value else {
            return Err(ProblemCode::PolicyUnknown);
        };
        union.extend(members);
    }
    Ok(MetricReduction {
        unscaled: union.len() as i128,
        member_set_digest: Some(digest(&union, "digest")?),
    })
}

fn gauge(
    algorithm: &str,
    policy: &AggregationPolicy,
    window: &AggregateWindow,
    samples: &[(i64, i128)],
) -> Result<i128, ProblemCode> {
    let options = policy.gauge.as_ref().ok_or(ProblemCode::PolicyUnknown)?;
    let zero = options.declared_zero.then_some(0);
    match algorithm {
        LATEST => samples
            .last()
            .map(|&(_, value)| value)
            .or(zero)
            .ok_or(ProblemCode::UsageConflict),
        MAX => samples
            .iter()
            .map(|&(_, value)| value)
            .max()
            .or(zero)
            .ok_or(ProblemCode::UsageConflict),
        WEIGHTED => {
            let start = micros(window.interval.start);
            let end = micros(window.interval.end);
            let seconds = policy
                .time_weight_unit_seconds
                .filter(|&s| s != 0)
                .ok_or(ProblemCode::PolicyUnknown)?;
            let initial = match samples.first() {
                Some(&(at, value)) if at <= start => value,
                _ => zero.ok_or(ProblemCode::UsageConflict)?,
            };
            let mut at = start;
            let mut value = initial;
            let divisor = i128::from(seconds) * 1_000_000;
            let mut whole = 0i128;
            let mut remainder = 0i128;
            for (next, sample) in samples.iter().copied().chain([(end, 0)]) {
                let next = next.max(start);
                let elapsed = i128::from(next - at);
                // Split before multiplying. The remainder is bounded by the
                // divisor times the window duration, even for large samples.
                whole = (value / divisor)
                    .checked_mul(elapsed)
                    .and_then(|term| whole.checked_add(term))
                    .ok_or(ProblemCode::ValidationInvalid)?;
                remainder += (value % divisor) * elapsed;
                (at, value) = (next, sample);
            }
            // Keep the whole quotient's parity when the mode is half-even.
            let parity = whole % 2;
            let rounded = policy
                .rounding
                .divide(remainder + parity * divisor, divisor)?;
            (whole - parity)
                .checked_add(rounded)
                .ok_or(ProblemCode::ValidationInvalid)
        }
        _ => Err(ProblemCode::PolicyUnknown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GaugeOptions, Interval, UsageRounding};

    #[test]
    fn distinct_vector_counts_overlapping_members_once() -> Result<(), ProblemCode> {
        // usage/aggregation/distinct: overlap, using the admitted opaque references.
        let left = UsageValue::Members {
            members: vec!["m1".into(), "m2".into()],
        };
        let right = UsageValue::Members {
            members: vec!["m2".into(), "m3".into()],
        };
        let result = distinct([&left, &right])?;
        assert_eq!(result.unscaled, 3);
        assert_eq!(
            result.member_set_digest.as_deref(),
            Some("sha256:d41087c3f973dcc7441ef7a33c556e13d1b4ee76ca1c5e1bc3fb488bdcdc85e3")
        );
        Ok(())
    }

    #[test]
    fn gauge_vectors_match_donor() -> Result<(), Box<dyn std::error::Error>> {
        let window = AggregateWindow {
            metric_ref: "gauge".into(),
            metric_version: "1".into(),
            group: BTreeMap::new(),
            interval: Interval {
                start: "1970-01-01T00:00:00Z".parse()?,
                end: "1970-01-01T01:00:00Z".parse()?,
            },
        };
        let policy = AggregationPolicy {
            metric_digest: String::new(),
            unit: "seat".into(),
            quantity_scale: 0,
            algorithm: Builtin(WEIGHTED).version(),
            gauge: Some(GaugeOptions {
                carry_forward: true,
                max_carry_seconds: None,
                declared_zero: false,
            }),
            time_weight_unit_seconds: Some(3600),
            rounding: UsageRounding::HalfUp,
            contract_ref: "finality".into(),
            contract_version: 1,
        };
        // usage/aggregation/gauge: time_weighted, tie_latest, max.
        assert_eq!(
            gauge(
                WEIGHTED,
                &policy,
                &window,
                &[(-10_000_000, 2), (1_800_000_000, 6)]
            ),
            Ok(4)
        );
        assert_eq!(
            gauge(
                LATEST,
                &policy,
                &window,
                &[(100_000_000, 5), (100_000_000, 7), (200_000_000, 6)]
            ),
            Ok(6)
        );
        assert_eq!(
            gauge(
                MAX,
                &policy,
                &window,
                &[
                    (-10_000_000, 5),
                    (10_000_000, 3),
                    (20_000_000, 9),
                    (30_000_000, 4)
                ]
            ),
            Ok(9)
        );
        let large = 10i128.pow(35);
        assert_eq!(gauge(WEIGHTED, &policy, &window, &[(0, large)]), Ok(large));
        Ok(())
    }
}
