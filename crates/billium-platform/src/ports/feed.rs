use billium_core::PrefixedUlid;
use billium_ports::PortFuture;

use crate::{FeedFilter, FeedRef, FeedSelection, JsonObject};

/// Open a feed under the authenticated caller scope.
pub struct OpenFeed {
    /// Candidate identity. A retry returns the original subscription for the command key.
    pub subscription_ref: PrefixedUlid,
    /// Explicit nonempty selection.
    pub filter: FeedFilter,
}

/// Capture a snapshot and pin the tail until acknowledgement or expiry.
pub struct BootstrapFeed {
    /// Subscription and pinned selection.
    pub reference: FeedRef,
    /// Candidate retention lease ID.
    pub lease_ref: PrefixedUlid,
    /// Candidate immutable snapshot ID.
    pub snapshot_ref: PrefixedUlid,
}

/// Acknowledge durable custody of a verified snapshot.
pub struct AcknowledgeBootstrap {
    /// Subscription and pinned selection.
    pub reference: FeedRef,
    /// Lease from the snapshot response.
    pub lease_ref: PrefixedUlid,
    /// Verified digest returned in the bootstrap.
    pub snapshot_digest: String,
}

/// Read the next physical page under a pinned selection.
pub struct ReadFeed {
    /// Subscription and pinned selection.
    pub reference: FeedRef,
    /// Opaque cursor, or None to start from the subscription's origin.
    pub cursor: Option<String>,
    /// Number of physical rows to scan (1 to 1000).
    pub limit: u16,
}

/// Read installed module projections on the same scoped snapshot as the outbox
/// boundary. Implementations must only perform reads using the supplied transaction.
pub trait FeedSnapshotSource<Tx>: Send + Sync {
    /// Return the snapshot rows for a registered source key, or fail closed.
    fn snapshot<'a>(
        &'a self,
        tx: &'a mut Tx,
        key: &'a str,
        selection: &'a FeedSelection,
    ) -> PortFuture<'a, Vec<JsonObject>>;
}
