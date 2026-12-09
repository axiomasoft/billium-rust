use billium_core::{PrefixedUlid, ProblemCode, ProblemDetails};
use serde::Deserialize;

use crate::{
    DocumentCommand, DocumentRenderer, DocumentScope, DocumentStorage, RenderDocumentInput,
    RequestRender, StoredBlob, TaxSnapshotPort,
};

/// Execute a durable render request and attach its result under a second receipt.
pub struct RenderDocument {
    /// Render request and its candidate receipt.
    pub request: DocumentCommand<RequestRender>,
    /// Candidate receipt for attaching the artifact.
    pub completion_id: PrefixedUlid,
}

/// Record a delivery attempt for a ready render using the installed channel.
/// The command bus idempotency key is the attempt key.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordDocumentDeliveryAttempt {
    /// Ready render selected by the host.
    pub render_request_ref: PrefixedUlid,
}

/// Run host ports only after persistence has loaded and committed the approved basis.
pub async fn produce_artifact(
    scope: DocumentScope<'_>,
    input: &RenderDocumentInput,
    blob_ref: PrefixedUlid,
    renderer: &dyn DocumentRenderer,
    storage: &dyn DocumentStorage,
    tax: &dyn TaxSnapshotPort,
) -> Result<StoredBlob, ProblemDetails> {
    if renderer.version() != &input.request.renderer {
        return Err(ProblemCode::CapabilityUnsupported.into());
    }
    let snapshot = tax.resolve(scope, input).await.map_err(|p| p.code())?;
    if snapshot != input.finalization.tax_snapshot {
        return Err(ProblemCode::InvoiceFrozen.into());
    }
    let artifact = renderer.render(scope, input).await.map_err(|p| p.code())?;
    let blob = artifact.describe(blob_ref)?;
    storage
        .store(scope, &blob, &artifact.bytes)
        .await
        .map_err(|p| p.code())?;
    Ok(blob)
}
