//! Test-side P9.1 inbox. Preserve the accepted bytes and park conflicting deliveries.
use billium_finbridge::FactProjector;
use serde_json::Value;
use std::collections::{HashMap, hash_map::Entry};

#[derive(Default)]
pub(super) struct Inbox {
    pub(super) accepted: HashMap<String, (String, Vec<u8>)>,
    pub(super) quarantine: Vec<Vec<u8>>,
}

impl Inbox {
    pub(super) fn ingest(
        &mut self,
        projector: &FactProjector,
        raw: &[u8],
    ) -> Result<&'static str, Box<dyn std::error::Error>> {
        let mut envelope: Value = serde_json::from_slice(raw)?;
        for field in ["schema", "sourceFactRef", "digest"] {
            envelope
                .as_object_mut()
                .ok_or("expected an envelope object")?
                .remove(field);
        }
        let fact = projector.project(envelope.to_string().as_bytes())?;
        assert_eq!(raw, fact.canonical_bytes());
        Ok(
            match self.accepted.entry(fact.source_fact_ref().to_owned()) {
                Entry::Vacant(slot) => {
                    slot.insert((fact.economic_content_sha256().to_owned(), raw.to_vec()));
                    "applied"
                }
                Entry::Occupied(slot) if slot.get().0 == fact.economic_content_sha256() => {
                    "noopAlreadyApplied"
                }
                Entry::Occupied(_) => {
                    self.quarantine.push(raw.to_vec());
                    "PAYLOAD_CONFLICT_SAME_FACT_REF"
                }
            },
        )
    }
}
