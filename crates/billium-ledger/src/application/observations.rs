use billium_core::{ProblemCode, UtcTimestamp, scan_json_strict};
use billium_platform::JsonObject;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Intake of signed/canonical bytes from host ingress, or recovery of the authenticated partition.
pub enum PaymentObservationCommand {
    /// The dispatch key is a fresh ibx_ candidate whose ULID body is reserved by the host for this delivery.
    Receive {
        /// Unmodified payment.observation.v1.
        bytes: String,
    },
    /// Resume contiguous work and retries whose original charge now exists.
    DrainParked,
}

/// Durable result for the addressed delivery or number of recovered deliveries.
#[derive(Debug)]
pub enum PaymentObservationResult {
    /// Original economic result reference.
    Applied(String),
    /// Canonical ledger.observation_custody.v1 response.
    Parked(JsonObject),
    /// Number of deliveries processed by the recovery command.
    Drained(usize),
}

impl PaymentObservationResult {
    /// HTTP mapping used by the ledger ingress.
    pub fn status_code(&self) -> u16 {
        if matches!(self, Self::Parked(_)) {
            202
        } else {
            200
        }
    }
}

/// Compare one original charge with its validated, succeeded refund details.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReconcileRefunds {
    /// Original executor.
    pub source_authority: String,
    /// External charge reference.
    pub payment_ref: String,
    /// Compare only when all received revisions precede this consistency-window cutoff.
    pub received_through: UtcTimestamp,
}

impl PaymentObservationResult {
    /// Build the signed-ingress response body for a delivery in durable custody.
    pub fn parked(
        installation: &str,
        seller: &str,
        environment: &str,
        status: &str,
    ) -> Result<Self, ProblemCode> {
        if !matches!(status, "parked_gap" | "parked_dependency") {
            return Err(ProblemCode::ValidationInvalid);
        }
        let mut body = json!({"schema":"ledger.observation_custody.v1","installationRef":installation,
            "sellerRef":seller,"environment":environment,"custodyStatus":status,
            "code":ProblemCode::ObservationParked.as_str(),"receipt":"none"});
        body["digest"] = json!(
            scan_json_strict(body.to_string().as_bytes())
                .and_then(|v| v.envelope_digest("digest"))
                .map_err(|_| ProblemCode::ValidationInvalid)?
        );
        Ok(Self::Parked(JsonObject::encode(&body)?))
    }
}
