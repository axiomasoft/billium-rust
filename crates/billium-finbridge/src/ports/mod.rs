use crate::FactError;
use serde_json::Value;

/// Contract check on a completed envelope before it can enter the outbox.
pub(crate) trait FactContract {
    fn validate(&self, envelope: &Value) -> Result<(), FactError>;
}
