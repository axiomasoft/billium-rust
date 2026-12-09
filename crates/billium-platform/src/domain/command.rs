use crate::JsonObject;
use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp, scan_json_strict};

/// A verified input with its canonical envelope digest and a fresh candidate receipt ID.
/// Host code supplies the ID. Replays always return the ID assigned by the first writer.
#[derive(Debug)]
pub struct FinancialCommand {
    /// Candidate identity for the first claim.
    id: PrefixedUlid,
    input: JsonObject,
    digest: String,
}

impl FinancialCommand {
    /// Compute the idempotency digest from all input members except the root digest.
    pub fn new(id: PrefixedUlid, input: &[u8]) -> Result<Self, ProblemCode> {
        if id.prefix() != "cmd" {
            return Err(ProblemCode::ValidationInvalid);
        }
        let input = scan_json_strict(input).map_err(|_| ProblemCode::ValidationInvalid)?;
        let digest = input
            .envelope_digest("digest")
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        let input: JsonObject = input.decode().map_err(|_| ProblemCode::ValidationInvalid)?;
        if input
            .0
            .get("digest")
            .is_some_and(|declared| declared.as_str() != Some(&digest))
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(Self { id, input, digest })
    }

    /// Validated input for the selected operation.
    pub fn input(&self) -> &JsonObject {
        &self.input
    }

    /// Digest for the scoped unique claim.
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// Candidate receipt ID.
    pub fn id(&self) -> &PrefixedUlid {
        &self.id
    }
}

/// Immutable publication produced by an accepted transition.
pub struct OutboxEvent {
    /// Stable evt_ identifier.
    pub id: PrefixedUlid,
    /// Contract event type.
    pub topic: String,
    /// Injected instant of the transition.
    pub occurred_at: UtcTimestamp,
    /// Canonical event payload.
    pub payload: JsonObject,
}

/// Result and pending publications from one successful domain mutation.
pub struct AppliedCommand {
    /// Legacy receipt class.
    pub class: String,
    /// Result body persisted for replay.
    pub body: JsonObject,
    /// Events in operation order.
    pub events: Vec<OutboxEvent>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BusinessRefusal, ReceiptResult};

    #[test]
    fn validates_and_hashes_the_original_command() -> Result<(), ProblemCode> {
        let id = PrefixedUlid::from_parts("cmd", 0, 0, 1).expect("fixture id");
        let digest = "sha256:5041bf1f713df204784353e82f6a4a535931cb64f1f4b4a5aeaffcb720918b22";
        let signed_body = format!(r#"{{"digest":"{digest}","x":1}}"#);
        for body in [r#"{"x":1}"#, &signed_body] {
            assert_eq!(
                FinancialCommand::new(id.clone(), body.as_bytes())?.digest(),
                digest
            );
        }
        for body in ["[]", r#"{"x":1,"x":1}"#, r#"{"x":1,"digest":"bad"}"#] {
            assert_eq!(
                FinancialCommand::new(id.clone(), body.as_bytes()).expect_err("invalid input"),
                ProblemCode::ValidationInvalid
            );
        }
        Ok(())
    }

    #[test]
    fn preserves_legacy_result_shapes() -> Result<(), ProblemCode> {
        // IdempotencyStoreTest::test_replay_preserves_nested_json_objects_lists_and_numeric_object_keys.
        let body = JsonObject::parse(br#"{"metadata":{},"list":[],"nested":[{"z":{},"a":{"items":[],"map":{"1":"one","0":"zero"}}}]}"#)?;
        let result = ReceiptResult::Accepted {
            class: "test.receipt".into(),
            body,
        };
        let expected = r#"{"body":{"list":[],"metadata":{},"nested":[{"a":{"items":[],"map":{"0":"zero","1":"one"}},"z":{}}]},"class":"test.receipt"}"#;
        assert_eq!(result.canonical()?, expected);
        assert_eq!(ReceiptResult::from_stored(expected.as_bytes())?, result);
        let refused = ReceiptResult::Refused(BusinessRefusal {
            problem: ProblemCode::RefundCapacityExceeded,
            detail: "no capacity".into(),
        });
        let expected = r#"{"detail":"no capacity","problem":"billium.refund.capacity_exceeded"}"#;
        assert_eq!(refused.canonical()?, expected);
        assert_eq!(ReceiptResult::from_stored(expected.as_bytes())?, refused);
        Ok(())
    }
}
