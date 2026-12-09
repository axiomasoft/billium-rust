use std::{collections::BTreeMap, error::Error, sync::Arc};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use billium_core::{ProblemCode, UtcTimestamp};
use billium_documents::{
    DocumentDelivery, DocumentRenderer, DocumentScope, DocumentStorage, RenderDocumentInput,
    RenderVersion, RenderedArtifact, StoredBlob, TaxSnapshotPort,
};
use billium_platform::JsonObject;
use billium_ports::PortFuture;
use billium_store_pg::{PgDocumentRendering, PgStore};
use serde::Deserialize;

use super::transport::{Call, Endpoint, EndpointConfig, Transport};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RenderConfig {
    active: String,
    renderers: BTreeMap<String, RenderEntry>,
    storage: EndpointConfig,
    delivery_channel: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenderEntry {
    revision: RenderVersion,
    endpoint: EndpointConfig,
}

struct Documents {
    transport: Arc<Transport>,
    active: RenderVersion,
    renderers: Vec<(String, RenderVersion, Endpoint)>,
    storage: Endpoint,
    delivery_channel: String,
}

impl RenderConfig {
    pub(super) fn build(
        self,
        transport: Arc<Transport>,
        store: &PgStore,
    ) -> Result<PgDocumentRendering, Box<dyn Error>> {
        let active = self
            .renderers
            .get(&self.active)
            .ok_or("missing active host SPI renderer")?
            .revision
            .clone();
        let mut renderers = Vec::new();
        for (binding, entry) in self.renderers {
            let revision = entry.revision;
            if !billium_platform::valid_reference(&binding)
                || !revision.is_valid()
                || renderers
                    .iter()
                    .any(|(_, installed, _)| installed == &revision)
            {
                return Err("invalid or duplicate host SPI render revision".into());
            }
            renderers.push((binding, revision, entry.endpoint.build()?));
        }
        if !billium_platform::valid_reference(&self.delivery_channel) {
            return Err("invalid host SPI delivery channel".into());
        }
        let host = Arc::new(Documents {
            transport,
            active,
            renderers,
            storage: self.storage.build()?,
            delivery_channel: self.delivery_channel,
        });
        Ok(PgDocumentRendering::new(
            store.clone(),
            host.clone(),
            host.clone(),
            host.clone(),
            host,
        ))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Artifact {
    content_type: String,
    bytes: String,
}

impl DocumentRenderer for Documents {
    fn version(&self) -> &RenderVersion {
        &self.active
    }

    fn supports(&self, version: &RenderVersion) -> bool {
        self.renderers
            .iter()
            .any(|(_, installed, _)| installed == version)
    }

    fn render<'a>(
        &'a self,
        scope: DocumentScope<'a>,
        input: &'a RenderDocumentInput,
    ) -> PortFuture<'a, RenderedArtifact> {
        Box::pin(async move {
            let (binding, _, endpoint) = self
                .renderers
                .iter()
                .find(|(_, revision, _)| revision == &input.request.renderer)
                .ok_or(ProblemCode::CapabilityUnsupported)?;
            let call = Call {
                operation: "document.render",
                scope: scope.into(),
                binding,
                namespace: None,
                idempotency_key: None,
            };
            let artifact: Artifact = self
                .transport
                .invoke(
                    endpoint,
                    call,
                    serde_json::json!({
                        "request": input.request, "document": input.document,
                        "finalization": input.finalization, "profile": input.profile,
                    }),
                )
                .await?;
            Ok(RenderedArtifact {
                content_type: artifact.content_type,
                bytes: URL_SAFE_NO_PAD
                    .decode(artifact.bytes)
                    .map_err(|_| ProblemCode::ValidationInvalid)?,
            })
        })
    }
}

impl DocumentStorage for Documents {
    fn store<'a>(
        &'a self,
        scope: DocumentScope<'a>,
        blob: &'a StoredBlob,
        bytes: &'a [u8],
    ) -> PortFuture<'a, ()> {
        Box::pin(async move {
            let call = Call {
                operation: "document.store",
                scope: scope.into(),
                binding: "storage",
                namespace: None,
                idempotency_key: Some(blob.blob_ref.as_str()),
            };
            Ok(self
                .transport
                .invoke(
                    &self.storage,
                    call,
                    serde_json::json!({
                        "blob": blob, "bytes": URL_SAFE_NO_PAD.encode(bytes),
                    }),
                )
                .await?)
        })
    }

    fn issue_read_grant<'a>(
        &'a self,
        scope: DocumentScope<'a>,
        blob: &'a StoredBlob,
        expires_at: UtcTimestamp,
    ) -> PortFuture<'a, String> {
        Box::pin(async move {
            let call = Call {
                operation: "document.readGrant",
                scope: scope.into(),
                binding: "storage",
                namespace: None,
                idempotency_key: None,
            };
            Ok(self
                .transport
                .invoke(
                    &self.storage,
                    call,
                    serde_json::json!({
                        "blob": blob, "expiresAt": expires_at,
                    }),
                )
                .await?)
        })
    }
}

impl TaxSnapshotPort for Documents {
    fn resolve<'a>(
        &'a self,
        _: DocumentScope<'a>,
        input: &'a RenderDocumentInput,
    ) -> PortFuture<'a, JsonObject> {
        // The authorized document store is the source of the immutable approved evidence.
        Box::pin(async move { Ok(input.finalization.tax_snapshot.clone()) })
    }
}

impl DocumentDelivery for Documents {
    fn channel(&self) -> &str {
        &self.delivery_channel
    }
}
