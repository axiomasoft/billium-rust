use billium_core::{ProblemCode, scan_json_strict};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::canonical;
use crate::{JsonObject, Observation, ObservationGrant, OutboxCommand, valid_reference};

impl ObservationGrant {
    /// Compute the selected provenance key used by RLS.
    pub fn key(&self) -> Result<String, ProblemCode> {
        if !self.channel.starts_with(|c: char| c.is_ascii_lowercase())
            || !self
                .channel
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.'))
            || ![&self.channel, &self.source, &self.lineage, &self.partition]
                .into_iter()
                .all(|value| valid_reference(value))
            || self.origin.as_ref().is_some_and(|origin| {
                self.channel != "payment.observation"
                    || ![&origin.owner, &origin.account, &origin.root]
                        .into_iter()
                        .all(|value| valid_reference(value))
            })
        {
            return Err(ProblemCode::AuthDenied);
        }
        let bytes = canonical(self)?;
        scan_json_strict(bytes.as_bytes())
            .and_then(|doc| doc.envelope_digest("digest"))
            .map_err(|_| ProblemCode::ValidationInvalid)
    }
}

impl Observation {
    /// Validate canonical bytes and compare their actual origin to the verified grant.
    pub fn open(
        bytes: &str,
        grant: &ObservationGrant,
        coordinates: (&str, &str, &str),
    ) -> Result<Self, ProblemCode> {
        let invalid = |_| ProblemCode::ValidationInvalid;
        if bytes.len() > 65_536 {
            return Err(ProblemCode::ValidationInvalid);
        }
        let document = scan_json_strict(bytes.as_bytes()).map_err(invalid)?;
        let digest = document.envelope_digest("contentDigest").map_err(invalid)?;
        let canonical = document.canonical_bytes().map_err(invalid)?;
        let observation: Self = document
            .decode()
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        let (installation, seller, environment) = coordinates;
        if observation.seller_ref != seller
            || observation.environment != environment
            || observation
                .installation_ref
                .as_deref()
                .is_some_and(|value| value != installation)
            || observation.source_authority != grant.source
            || observation.source_lineage != grant.lineage
            || observation.partition_ref != grant.partition
            || grant.origin.as_ref().is_some_and(|origin| {
                observation.provider_account_ref.as_deref() != Some(&origin.account)
                    || observation
                        .original_payment_ref
                        .as_ref()
                        .unwrap_or(&observation.operation_ref)
                        != &origin.root
            })
        {
            return Err(ProblemCode::AuthDenied);
        }
        if !valid_reference(&observation.event_id)
            || !valid_reference(&observation.operation_ref)
            || observation.source_sequence < 1
            || observation.operation_revision < 0
            || digest != observation.content_digest
            || canonical != bytes.as_bytes()
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(observation)
    }
}

impl OutboxCommand {
    /// Encode the transport envelope with the same payload digest as CommandPersistence.
    pub fn canonical(&self) -> Result<String, ProblemCode> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Envelope<'a> {
            schema: &'a str,
            command_ref: &'a str,
            business_ref: &'a str,
            command_type: &'a str,
            payload_digest: String,
            payload: &'a JsonObject,
        }
        if self.id.prefix() != "cmd"
            || ![
                &self.command_ref,
                &self.business_ref,
                &self.owner_module,
                &self.schema,
                &self.command_type,
            ]
            .into_iter()
            .all(|value| valid_reference(value))
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        let bytes = self.payload.canonical()?;
        let payload_digest = format!("sha256:{:x}", Sha256::digest(bytes.as_bytes()));
        let wire = canonical(&Envelope {
            schema: &self.schema,
            command_ref: &self.command_ref,
            business_ref: &self.business_ref,
            command_type: &self.command_type,
            payload_digest,
            payload: &self.payload,
        })?;
        if wire.len() > 65_536 {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(wire)
    }
}
