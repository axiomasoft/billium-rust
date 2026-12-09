use billium_core::{PrefixedUlid, ProblemCode, RoundingMode, UtcTimestamp, div_rounded};
use billium_platform::valid_reference;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{CompletenessFrontier, Interval, LatePolicy};

/// Half-open event-time window and exact dimension group.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregateWindow {
    /// Metric identity.
    pub metric_ref: String,
    /// Immutable metric version.
    pub metric_version: String,
    /// Full grouping key configured for the metric.
    pub group: BTreeMap<String, String>,
    /// Inclusive start and exclusive end.
    pub interval: Interval,
}

impl AggregateWindow {
    pub(crate) fn validate(&self) -> Result<(), ProblemCode> {
        if self.interval.start.inner() >= self.interval.end.inner()
            || !valid_reference(&self.metric_ref)
            || !valid_reference(&self.metric_version)
            || self
                .group
                .iter()
                .any(|(k, v)| !valid_reference(k) || !valid_reference(v))
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

/// Reducer identity persisted with each frozen result.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ReducerVersion {
    /// Stable algorithm ID from the metric policy.
    pub id: String,
    /// Immutable implementation version.
    pub version: u32,
}

/// Gauge options pinned by the metric version.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GaugeOptions {
    /// Whether a preceding sample may initialize the window.
    pub carry_forward: bool,
    /// Inclusive sample age limit in seconds.
    pub max_carry_seconds: Option<u32>,
    /// Whether a missing initial value is a declared zero.
    pub declared_zero: bool,
}

/// Rounding rules used by the original usage reducer.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageRounding {
    /// Toward zero.
    Down,
    /// Away from zero.
    Up,
    /// Nearest, with ties away from zero.
    HalfUp,
    /// Nearest, with ties to an even integer.
    HalfEven,
}

impl UsageRounding {
    pub(crate) fn divide(self, num: i128, den: i128) -> Result<i128, ProblemCode> {
        let mode = match (self, num.is_negative()) {
            (Self::Down, true) | (Self::Up, false) => RoundingMode::Ceil,
            (Self::Down, false) | (Self::Up, true) => RoundingMode::Floor,
            (Self::HalfUp, _) => RoundingMode::HalfUp,
            (Self::HalfEven, _) => RoundingMode::HalfEven,
        };
        div_rounded(num, den, mode).map_err(|_| ProblemCode::ValidationInvalid)
    }
}

/// Trusted metric and finality policy bound to the aggregate.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregationPolicy {
    /// Digest of the immutable metric definition used at admission.
    pub metric_digest: String,
    /// Registered unit, also used for an empty complete window.
    pub unit: String,
    /// Exact output scale.
    pub quantity_scale: u8,
    /// Algorithm chosen by the trusted metric registration.
    pub algorithm: ReducerVersion,
    /// Options for gauge reducers.
    pub gauge: Option<GaugeOptions>,
    /// Positive billing divisor in seconds for weighted gauges.
    pub time_weight_unit_seconds: Option<u32>,
    /// Explicit rounding for weighted division.
    pub rounding: UsageRounding,
    /// Pinned finality contract identity.
    pub contract_ref: String,
    /// Pinned finality contract version.
    pub contract_version: u32,
}

/// Immutable identity and content digest of an admitted input.
#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregateMember {
    /// Admitted source authority.
    pub source: String,
    /// Fact identity within that source.
    pub fact_id: String,
    /// Admitted I-JSON revision.
    pub revision: i64,
    /// Digest of the normalized fact.
    pub fact_digest: String,
}

/// Reproducible content of a qualified aggregate.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregateContent {
    /// Scope seller bound into the digest.
    pub seller_ref: String,
    /// Scope environment bound into the digest.
    pub environment: String,
    /// Selected window and dimensions.
    pub window: AggregateWindow,
    /// Pinned reducer and policy.
    pub policy: AggregationPolicy,
    /// Exact fixed-scale result in decimal notation.
    pub quantity: String,
    /// Canonically ordered membership.
    pub members: Vec<AggregateMember>,
    /// Digest of the distinct union, when applicable.
    pub member_set_digest: Option<String>,
    /// Digest of the completeness evidence at freeze time.
    pub frontier_digest: String,
}

/// Immutable snapshot and the inputs needed to replay it after new admissions.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregateSnapshot {
    /// Internal aggregate identity.
    pub snapshot_ref: PrefixedUlid,
    /// Digest of the canonical aggregate content.
    pub snapshot_digest: String,
    /// One-based revision of the window series, encoded as a decimal string.
    pub snapshot_revision: String,
    /// Digest of the previous snapshot, if present.
    pub predecessor_digest: Option<String>,
    /// Canonical content used for the digest.
    pub content: AggregateContent,
    /// Finality contract and immutable evidence captured during freeze.
    pub frontier: CompletenessFrontier,
}

impl AggregateSnapshot {
    /// Confirm whether finality permits replacing the current head.
    pub fn permits_replacement(&self, expected: Option<&str>) -> bool {
        expected.is_none_or(|digest| digest == self.snapshot_digest)
            && self.frontier.contract.reopen_allowed
            && self.frontier.contract.post_final_policy == LatePolicy::AcceptAdjust
    }
}

pub(crate) fn micros(time: UtcTimestamp) -> i64 {
    time.inner().as_microsecond()
}
