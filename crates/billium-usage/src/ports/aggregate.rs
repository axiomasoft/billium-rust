use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use serde::Serialize;

use crate::{AggregateWindow, AggregationPolicy, FactV2, ReducerVersion};

/// Trusted pure algorithm over admitted, effective facts.
pub trait MetricReducer: Send + Sync {
    /// Immutable registry key.
    fn version(&self) -> ReducerVersion;

    /// Reduce the exact members in deterministic order.
    fn reduce(
        &self,
        policy: &AggregationPolicy,
        window: &AggregateWindow,
        members: &[&FactV2],
    ) -> Result<MetricReduction, ProblemCode>;
}

/// Exact reducer result at the requested quantity scale.
pub struct MetricReduction {
    /// Signed unscaled result.
    pub unscaled: i128,
    /// Digest of the distinct union, when applicable.
    pub member_set_digest: Option<String>,
}

/// Freeze a qualified window under a trusted policy.
pub struct FreezeAggregate {
    /// Fresh command identity.
    pub id: PrefixedUlid,
    /// Event time injected by the host.
    pub received_at: UtcTimestamp,
    /// Versioned command body.
    pub input: FreezeAggregateInput,
}

/// Input bound to the idempotency key.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FreezeAggregateInput {
    /// Selected window and grouping.
    pub window: AggregateWindow,
    /// Policy from the trusted metric registration.
    pub policy: AggregationPolicy,
    /// Optional optimistic check on the current head.
    pub expected_head_digest: Option<String>,
}

/// Read a frozen snapshot, recalculating it from its pinned member revisions.
pub struct ReadAggregate {
    /// Snapshot identity returned by freeze.
    pub snapshot_ref: PrefixedUlid,
}
