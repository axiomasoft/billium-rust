use billium_core::{DecimalId, PrefixedUlid, UtcTimestamp};
use billium_platform::JsonObject;
use billium_ports::PortFuture;
use serde::{Deserialize, Serialize};

use crate::{
    DocumentFinalization, DocumentProfile, LegalDocument, ReadyRender, RenderVersion,
    RenderedArtifact, RequestRender, StoredBlob,
};

/// Authorized coordinates forwarded unchanged to host adapters.
#[derive(Clone, Copy)]
pub struct DocumentScope<'a> {
    /// Native tenant identity.
    pub tenant: &'a str,
    /// Installation within the tenant.
    pub installation: &'a str,
    /// Seller within the installation.
    pub seller: &'a str,
    /// Live or test environment.
    pub environment: &'a str,
}

/// Input loaded from an issued document and its immutable approved basis.
pub struct RenderDocumentInput {
    /// Requested template, renderer and locale.
    pub request: RequestRender,
    /// Issued document, including the allocated legal number.
    pub document: LegalDocument,
    /// Frozen lines, buyer, terms and tax evidence.
    pub finalization: DocumentFinalization,
    /// Frozen seller profile.
    pub profile: DocumentProfile,
}

/// Host-provided deterministic renderer. Invoked after the request commits.
pub trait DocumentRenderer: Send + Sync {
    /// Implementation identity supplied by the host.
    fn version(&self) -> &RenderVersion;

    /// Whether this host can still run the frozen renderer revision.
    fn supports(&self, version: &RenderVersion) -> bool {
        self.version() == version
    }

    /// Produce bytes from the issued basis.
    fn render<'a>(
        &'a self,
        scope: DocumentScope<'a>,
        input: &'a RenderDocumentInput,
    ) -> PortFuture<'a, RenderedArtifact>;
}

/// Host-provided storage. Object identity is scoped by all four coordinates.
pub trait DocumentStorage: Send + Sync {
    /// Store the exact bytes under the supplied blob identity. Repeated writes of the
    /// same digest must succeed and writes of different bytes must be refused.
    fn store<'a>(
        &'a self,
        scope: DocumentScope<'a>,
        blob: &'a StoredBlob,
        bytes: &'a [u8],
    ) -> PortFuture<'a, ()>;

    /// Issue a scoped grant for an existing object, after the database read commits.
    fn issue_read_grant<'a>(
        &'a self,
        scope: DocumentScope<'a>,
        blob: &'a StoredBlob,
        expires_at: UtcTimestamp,
    ) -> PortFuture<'a, String>;
}

/// Host declaration of the delivery channel serviced by the transactional relay.
pub trait DocumentDelivery: Send + Sync {
    /// Configured destination for the delivery event.
    fn channel(&self) -> &str;
}

/// Host port that resolves tax evidence by the immutable approved basis.
pub trait TaxSnapshotPort: Send + Sync {
    /// Resolve approved evidence. A changed snapshot invalidates rendering.
    fn resolve<'a>(
        &'a self,
        scope: DocumentScope<'a>,
        input: &'a RenderDocumentInput,
    ) -> PortFuture<'a, JsonObject>;
}

/// Scoped selector for an existing ready render.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderSelector {
    /// Issued document identity.
    pub document_ref: PrefixedUlid,
    /// Template name.
    pub template_id: String,
    /// Render locale.
    pub locale: String,
    /// Grant lifetime in seconds. Defaults to 300.
    pub ttl_seconds: Option<DecimalId>,
    /// Optional exact render request to read.
    pub render_request_ref: Option<PrefixedUlid>,
}

/// Read a render at an injected instant.
pub struct ReadRender {
    /// Wire selector.
    pub selector: RenderSelector,
    /// Trusted clock supplied by the host.
    pub at: UtcTimestamp,
}

/// Access to a ready render within the caller's authorized scope.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadRenderResult {
    /// Persisted render metadata.
    pub render: ReadyRender,
    /// Short-lived storage grant.
    pub temporary_url: String,
    /// Grant expiry in UTC.
    pub expires_at: UtcTimestamp,
}
