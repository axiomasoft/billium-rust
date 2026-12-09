use billium_core::{PrefixedUlid, UtcTimestamp};
use serde::{Deserialize, Serialize};

/// Verified original owner of a qualified observation. Host admission resolves
/// this tuple from the signed origin proof before constructing the grant.
#[derive(Debug, Clone, Serialize)]
pub struct ObservationOrigin {
    /// Original intent-owner namespace.
    pub owner: String,
    /// Provider account covered by the proof.
    pub account: String,
    /// Root operation covered by the proof.
    pub root: String,
}

/// Host-authenticated selection of exactly one observation stream.
#[derive(Debug, Clone, Serialize)]
pub struct ObservationGrant {
    /// Stable custody channel, e.g. payment.observation.
    pub channel: String,
    /// Allowed source authority.
    pub source: String,
    /// Selected source lineage.
    pub lineage: String,
    /// Selected physical partition.
    pub partition: String,
    /// Provenance of a qualified stream.
    pub origin: Option<ObservationOrigin>,
}

/// Custody-relevant fields of the legacy signed observation envelope.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    /// Stable external event reference.
    pub event_id: String,
    /// Original root content digest.
    pub content_digest: String,
    /// Signing source authority.
    pub source_authority: String,
    /// Generation of the source.
    pub source_lineage: String,
    /// Origin partition.
    pub partition_ref: String,
    /// Position within the source partition.
    pub source_sequence: i64,
    /// Legacy seller reference.
    pub seller_ref: String,
    /// Billing environment.
    pub environment: String,
    /// Legacy installation reference, when emitted.
    pub installation_ref: Option<String>,
    /// Provider account, when emitted.
    pub provider_account_ref: Option<String>,
    /// Original provider payment for qualified derived observations.
    pub original_payment_ref: Option<String>,
    /// Operation being observed.
    pub operation_ref: String,
    /// Revision of the operation.
    pub operation_revision: i64,
}

/// One custody root runs at most one economic handler.
pub enum InboxCommand {
    /// Take custody of canonical bytes verified by host ingress.
    Receive {
        /// Candidate partition ID for the first arrival in the stream.
        partition_id: PrefixedUlid,
        /// Canonical observation envelope.
        bytes: String,
        /// Financial receipt candidate, omitted for raw custody.
        application_id: Option<PrefixedUlid>,
    },
    /// Apply the next contiguous delivery in the authenticated stream.
    Drain(PrefixedUlid),
    /// Retry the addressed dependency-parked delivery when due.
    Retry {
        /// Financial receipt candidate for this attempt.
        application_id: PrefixedUlid,
        /// Injected instant for checking the retry deadline.
        now: UtcTimestamp,
    },
}

/// One permitted economic disposition from the installed observation handler.
pub enum InboxEffect {
    /// Durable result reference produced by the handler.
    Applied(String),
    /// Retryable dependency, with an explicit next attempt instant.
    ParkedDependency(UtcTimestamp),
    /// Terminal business conflict. Any handler writes are rolled back.
    Quarantined,
}

/// The status of a custody command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CustodyDisposition {
    /// No eligible work in the selected stream.
    Idle,
    /// First durable custody or its resulting disposition.
    Received,
    /// Existing event with the same digest, without a repeated effect.
    Duplicate,
    /// Existing event with different bytes, preserved in quarantine.
    Conflict,
}

/// Durable observation receipt or idle result.
#[derive(Debug, Eq, PartialEq)]
pub struct CustodyResult {
    /// What this command did.
    pub disposition: CustodyDisposition,
    /// Original inbox identity.
    pub id: Option<PrefixedUlid>,
    /// Persisted disposition such as applied or parked_gap.
    pub status: Option<String>,
    /// Original result reference when applied.
    pub result_ref: Option<String>,
}
