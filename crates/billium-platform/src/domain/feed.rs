use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{JsonObject, valid_reference};

/// Catalog revision and envelope schema for the existing outbox lane.
pub const EVENT_CONTRACT_REVISION: &str = "events-2026-10-v1";
/// Envelope schema selected on the existing outbox lane.
pub const EVENT_ENVELOPE_SCHEMA: &str = "billium.event.v1";

/// Catalog entry registered by the host for an installed module.
pub struct FeedContract {
    /// Public event type written to the outbox.
    pub event_type: &'static str,
    /// Snapshot reader key, or None when this event requires replay from origin.
    pub snapshot_source: Option<&'static str>,
}

/// Explicit immutable selection negotiated when opening a feed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedFilter {
    /// Event catalog revision.
    pub event_contract_revision: String,
    /// Selected envelope schemas.
    pub envelope_schemas: Vec<String>,
    /// Selected event types.
    pub event_types: Vec<String>,
}

impl FeedFilter {
    /// Normalize the selection before computing its digest.
    pub fn normalize(&mut self) -> Result<(), ProblemCode> {
        self.event_types.sort_unstable();
        self.event_types.dedup();
        self.envelope_schemas.sort_unstable();
        self.envelope_schemas.dedup();
        if self.event_contract_revision != EVENT_CONTRACT_REVISION
            || self.envelope_schemas != [EVENT_ENVELOPE_SCHEMA]
            || self.event_types.is_empty()
            || !self.event_types.iter().all(|value| valid_reference(value))
        {
            return Err(ProblemCode::SchemaUnsupported);
        }
        Ok(())
    }
}

/// Authenticated source coordinates, including its current installation incarnation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedScope {
    /// Installation hosting the public events.
    pub installation_ref: String,
    /// Seller whose events may be observed.
    pub seller_ref: String,
    /// Test or live.
    pub environment: String,
    /// Installation incarnation in decimal text.
    pub lineage: String,
    /// Public events channel.
    pub channel: String,
    /// Authority producing the public events.
    pub source_authority: String,
}

/// Physical position, ordered by transaction ID first and outbox ordinal second.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "PositionWire", into = "PositionWire")]
pub struct FeedPosition {
    /// PostgreSQL full transaction ID.
    pub tx_id: u64,
    /// Physical ordinal in the outbox.
    pub ordinal: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PositionWire {
    tx_id: String,
    id: String,
}

impl From<FeedPosition> for PositionWire {
    fn from(position: FeedPosition) -> Self {
        Self {
            tx_id: position.tx_id.to_string(),
            id: position.ordinal.to_string(),
        }
    }
}

impl TryFrom<PositionWire> for FeedPosition {
    type Error = &'static str;

    fn try_from(wire: PositionWire) -> Result<Self, Self::Error> {
        let invalid = "invalid feed position";
        let tx_id: u64 = wire.tx_id.parse().map_err(|_| invalid)?;
        let ordinal: i64 = wire.id.parse().map_err(|_| invalid)?;
        if tx_id.to_string() != wire.tx_id
            || ordinal.to_string() != wire.id
            || ordinal < 0
            || (tx_id == 0) != (ordinal == 0)
        {
            return Err(invalid);
        }
        Ok(Self { tx_id, ordinal })
    }
}

/// Opaque cursor and its observed physical position.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedCursor {
    /// Authenticated token to pass back on the next read.
    pub token: String,
    /// Inspected position, encoded as decimal strings on the wire.
    pub position: FeedPosition,
}

/// Identifies a pinned subscription and its exact selection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedRef {
    /// Server-generated subscription identity.
    pub subscription_ref: PrefixedUlid,
    /// Digest of the source scope, catalog revision and filters.
    pub selection_digest: String,
}

/// Result of open, including the cursor at the origin.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedSelection {
    /// Subscription identity and digest.
    #[serde(flatten)]
    pub reference: FeedRef,
    /// Authenticated source scope pinned at open.
    pub scope: FeedScope,
    /// Catalog and filters pinned at open.
    #[serde(flatten)]
    pub filter: FeedFilter,
    /// Cursor for replay from origin, when retention allows.
    pub cursor: FeedCursor,
}

/// One pinned module snapshot and its handoff to the stream.
#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedBootstrap {
    /// Subscription identity and digest.
    #[serde(flatten)]
    pub reference: FeedRef,
    /// Retention lease.
    pub lease_ref: PrefixedUlid,
    /// Immutable snapshot identity.
    pub snapshot_ref: PrefixedUlid,
    /// Digest to verify before acknowledging the snapshot.
    pub snapshot_digest: String,
    /// Snapshot rows by installed source key.
    pub snapshots: BTreeMap<String, Vec<JsonObject>>,
    /// First position from which the reader can resume.
    pub cursor: FeedCursor,
    /// UTC expiry of the unacknowledged retention lease.
    pub expires_at: UtcTimestamp,
}

/// Native public outbox event. The stored payload is retained byte for byte.
#[derive(Debug, Eq, PartialEq)]
pub struct FeedEvent {
    /// Immutable event identity for consumer deduplication.
    pub id: PrefixedUlid,
    /// Public event type.
    pub event_type: String,
    /// The original UTC occurrence instant.
    pub occurred_at: UtcTimestamp,
    /// Stored JCS payload bytes.
    pub payload: String,
}

/// Read result. The cursor advances by the inspected physical page.
#[derive(Debug)]
pub struct FeedPage {
    /// Subscription identity and pinned selection digest.
    pub reference: FeedRef,
    /// Matching events from the physical page.
    pub events: Vec<FeedEvent>,
    /// Resume token to persist after processing.
    pub next_cursor: FeedCursor,
    /// Whether more physical rows were visible at this horizon.
    pub has_more: bool,
    /// The retained floor observed by this read.
    pub retained_floor: FeedPosition,
}
