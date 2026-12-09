use billium_core::{DecimalId, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_ledger::valid_digest;
use billium_platform::valid_reference;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Immutable identity of a template or renderer implementation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderVersion {
    /// Implementation name.
    pub name: String,
    /// Published version.
    pub version: String,
    /// Digest of the published implementation.
    pub digest: String,
}

impl RenderVersion {
    /// Check the published revision coordinates before admitting work.
    pub fn is_valid(&self) -> bool {
        valid_reference(&self.name) && valid_reference(&self.version) && valid_digest(&self.digest)
    }
}

/// Coordinates for a render of an already issued legal document.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestRender {
    /// Issued legal document.
    pub legal_document_ref: PrefixedUlid,
    /// Versioned template.
    pub template: RenderVersion,
    /// Versioned renderer.
    pub renderer: RenderVersion,
    /// Locale used by the template.
    pub locale: String,
}

impl RequestRender {
    /// Check the input before admitting work or calling a host port.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        if self.legal_document_ref.prefix() != "doc"
            || !self.template.is_valid()
            || !self.renderer.is_valid()
            || !valid_reference(&self.locale)
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

/// A verified binary render kept out of the command wire.
pub struct RenderedArtifact {
    /// Media type of the bytes.
    pub content_type: String,
    /// Bytes returned by the renderer.
    pub bytes: Vec<u8>,
}

impl RenderedArtifact {
    /// Compute the actual byte digest and bind the artifact to its stable blob identity.
    pub fn describe(&self, blob_ref: PrefixedUlid) -> Result<StoredBlob, ProblemCode> {
        let size = i64::try_from(self.bytes.len()).map_err(|_| ProblemCode::ValidationInvalid)?;
        let media_type = self
            .content_type
            .split_once('/')
            .is_some_and(|(kind, subtype)| {
                [kind, subtype].iter().all(|part| {
                    !part.is_empty()
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
                })
            });
        if !media_type || self.content_type.len() > 200 || blob_ref.prefix() != "blb" {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(StoredBlob {
            blob_ref,
            output_digest: format!("sha256:{:x}", Sha256::digest(&self.bytes)),
            content_type: self.content_type.clone(),
            byte_size: DecimalId::new(size).map_err(|_| ProblemCode::ValidationInvalid)?,
        })
    }
}

/// Durable metadata for an attached render. Access grants are issued separately.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredBlob {
    /// Scope-bound object identity.
    pub blob_ref: PrefixedUlid,
    /// SHA-256 of the exact rendered bytes.
    pub output_digest: String,
    /// Artifact media type.
    pub content_type: String,
    /// Positive byte count.
    pub byte_size: DecimalId,
}

/// Ready render returned by the command bus.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadyRender {
    /// Stable request identity shared by equivalent renders.
    pub render_request_ref: PrefixedUlid,
    /// Canonical digest of the render coordinates.
    pub render_key_digest: String,
    /// Issued legal document.
    pub legal_document_ref: PrefixedUlid,
    /// Stored artifact.
    pub blob: StoredBlob,
}

/// Delivery attempt recorded and queued atomically.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliveryAttempt {
    /// Identity of the queued attempt.
    pub attempt_ref: PrefixedUlid,
    /// Ready render to deliver.
    pub render: ReadyRender,
    /// Configured relay destination.
    pub channel: String,
    /// Injected time at which the attempt was queued.
    pub queued_at: UtcTimestamp,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_or_unsafe_artifacts_before_storage() -> Result<(), ProblemCode> {
        let id =
            PrefixedUlid::from_parts("blb", 0, 0, 1).map_err(|_| ProblemCode::ValidationInvalid)?;
        for (content_type, bytes) in [
            ("application/pdf", vec![]),
            ("application/pdf\r\nX-Header: injected", vec![1]),
        ] {
            let artifact = RenderedArtifact {
                content_type: content_type.into(),
                bytes,
            };
            assert_eq!(
                artifact.describe(id.clone()),
                Err(ProblemCode::ValidationInvalid)
            );
        }
        Ok(())
    }
}
