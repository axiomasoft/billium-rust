mod feed;

pub use feed::*;
mod custody;
mod delivery;

pub use custody::*;
pub use delivery::*;
mod command;
use billium_core::{PrefixedUlid, ProblemCode};
pub use command::{AppliedCommand, FinancialCommand, OutboxEvent};
use serde::{Deserialize, Serialize};

/// A JSON object checked at ingress, including duplicate keys and I-JSON numbers.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JsonObject(pub(crate) serde_json::Map<String, serde_json::Value>);

/// Byte bounds shared by command keys, receipt classes and opaque references.
pub fn valid_reference(value: &str) -> bool {
    (1..=200).contains(&value.len()) && !value.contains('\0')
}

/// A handler refusal. The problem catalog determines whether it is durable.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BusinessRefusal {
    /// Registered Billium problem.
    pub problem: ProblemCode,
    /// Original diagnostic preserved on replay.
    pub detail: String,
}

impl From<ProblemCode> for BusinessRefusal {
    fn from(problem: ProblemCode) -> Self {
        Self {
            problem,
            detail: String::new(),
        }
    }
}

/// Persisted PHP StoredOutcome::result shapes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ReceiptResult {
    /// Accepted financial command.
    Accepted {
        /// Command-specific receipt type.
        class: String,
        /// Original structured output.
        body: JsonObject,
    },
    /// A catalog-designated stored business refusal.
    Refused(BusinessRefusal),
}

/// Receipt identity stays fixed across process restarts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandReceipt {
    /// Persisted cmd_ ULID.
    pub id: PrefixedUlid,
    /// True only when dispatch returned an existing outcome.
    pub replayed: bool,
    /// Original result document.
    pub result: ReceiptResult,
}

mod module_lifecycle;
mod module_manifest;

pub use module_lifecycle::*;
pub use module_manifest::*;

mod authority;
pub use authority::{ExecutionRoute, IntentBinding};
