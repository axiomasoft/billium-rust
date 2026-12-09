use billium_core::{PrefixedUlid, UtcTimestamp};

use crate::JsonObject;

/// Independent relay lanes for public events and internal commands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryLane {
    /// Public event (eligible for retention pruning).
    Event,
    /// Internal command (retained for replay and audit).
    Command,
}

impl DeliveryLane {
    /// Internal publication ID prefix.
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Event => "evt",
            Self::Command => "cmd",
        }
    }
}

/// Internal publication prepared by an admitted command handler.
pub struct OutboxCommand {
    /// Internal publication ID.
    pub id: PrefixedUlid,
    /// Stable source command identity.
    pub command_ref: String,
    /// Reference of the domain operation.
    pub business_ref: String,
    /// Installed command owner module.
    pub owner_module: String,
    /// Legacy command schema.
    pub schema: String,
    /// Registered command type.
    pub command_type: String,
    /// Command body.
    pub payload: JsonObject,
}

/// One claimed delivery with immutable bytes and a lease generation.
#[derive(Debug)]
pub struct Delivery {
    /// Immutable publication identity.
    pub id: PrefixedUlid,
    /// Claim generation, retained across requeue.
    pub attempt: i64,
    /// Event type on the public lane, absent for a command envelope.
    pub event_type: Option<String>,
    /// Original occurrence instant on the public lane.
    pub occurred_at: Option<UtcTimestamp>,
    /// Canonical event payload or complete internal command envelope.
    pub bytes: String,
}

/// Relay operations for one authenticated seller.
pub enum DeliveryCommand {
    /// Claim up to 1000 due publications for the configured destination.
    Claim {
        /// Command or event lane.
        lane: DeliveryLane,
        /// Injected current instant.
        now: UtcTimestamp,
        /// Maximum deliveries to examine.
        limit: u16,
    },
    /// Compare and set the outcome against the held lease token and attempt.
    Finish {
        /// Publication ID from the claim.
        id: PrefixedUlid,
        /// Generation returned by the claim.
        attempt: i64,
        /// Injected outcome instant.
        now: UtcTimestamp,
        /// Whether the transport acknowledged the publication.
        delivered: bool,
    },
    /// Reset a parked delivery while retaining its attempts and identity.
    Requeue {
        /// Publication to requeue.
        id: PrefixedUlid,
        /// Instant when the publication becomes available.
        now: UtcTimestamp,
    },
}

/// Result of a relay command.
#[derive(Debug)]
pub enum DeliveryResult {
    /// Claims already committed and available to send outside the transaction.
    Claimed(Vec<Delivery>),
    /// Whether a finish or requeue changed the row.
    Changed(bool),
}
