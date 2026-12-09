use crate::CollectionNotification;
use billium_ports::PortFuture;

/// Trusted host transport for collection reminders.
pub trait CollectionNotificationPort<Scope>: Send + Sync {
    /// Deliver outside the billing transaction. The host must deduplicate by
    /// message ID within the authenticated scope and acknowledge prior delivery
    /// on replay, including after a lost response.
    fn deliver<'a>(
        &'a self,
        scope: &'a Scope,
        message: &'a CollectionNotification,
    ) -> PortFuture<'a, ()>;
}
