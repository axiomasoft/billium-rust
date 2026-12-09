use crate::{
    AttributionSnapshot, BillableStream, Dimension, FactV1, FactV2, MetricModel, UsageValue,
};
use billium_core::ProblemCode;

/// Scoped lookup of the immutable evidence required to admit usage.
pub trait UsageAttribution<Scope>: Send + Sync {
    /// Resolve the pinned inputs without performing an external write.
    fn resolve(
        &self,
        scope: &Scope,
        fact: SourceFact<'_>,
    ) -> impl Future<Output = Result<AdmissionEvidence, ProblemCode>> + Send;
}

/// Versioned input available to the host evidence provider.
pub enum SourceFact<'a> {
    /// Legacy fact requiring enrichment.
    V1(&'a FactV1),
    /// Enriched fact requiring validation against host evidence.
    V2(&'a FactV2),
}

/// Immutable metric version and attribution evidence owned by the host.
pub struct AdmissionEvidence {
    /// Metric identity from the pinned registration.
    pub metric_ref: String,
    /// Registered metric version.
    pub metric_version: String,
    /// Registered unit.
    pub unit: String,
    /// Authorized sources in the metric version.
    pub sources: Vec<String>,
    /// Digest of the metric version.
    pub metric_digest: String,
    /// Registered model.
    pub model: MetricModel,
    /// Registered dimensions.
    pub dimensions: Vec<String>,
    /// Registered billable stream.
    pub stream: BillableStream,
    /// Host mapping and billing period for the fact.
    pub snapshot: AttributionSnapshot,
    /// Maximum allowed revision under correction policy v2, if configured.
    pub max_revision: Option<i64>,
    /// Additional inputs pinned by the host for v1.
    pub legacy: Option<LegacyInputs>,
}

/// Host evidence required to upgrade v1 without inventing lost data.
pub struct LegacyInputs {
    /// Source payload digest.
    pub source_digest: String,
    /// Pinned exact value or membership evidence.
    pub value: UsageValue,
    /// Original grouping.
    pub grouping: Vec<Dimension>,
    /// Stable correction identity, when applicable.
    pub correction_ref: Option<String>,
}

/// Original usage envelope and injected admission metadata.
pub struct SubmitUsage {
    /// Fresh cmd_ identity supplied by the host.
    pub id: billium_core::PrefixedUlid,
    /// Host intake time and outbox event time.
    pub received_at: billium_core::UtcTimestamp,
    /// Unmodified authenticated transport bytes.
    pub original: Vec<u8>,
}

/// Versioned receipt in the same usage protocol as the source envelope.
pub struct UsageReceipt {
    /// Whether a committed admission already existed.
    pub replayed: bool,
    /// Canonical receipt body.
    pub body: billium_platform::JsonObject,
}

/// Scoped query for the most recent admitted revision of a source fact.
pub struct ReadUsageFact {
    /// Source authority.
    pub source: String,
    /// Source fact identity.
    pub fact_id: String,
}

/// Durable admitted revision.
pub struct StoredUsageFact {
    /// Original bytes submitted by the source.
    pub original: Vec<u8>,
    /// Validated v2 fact used by downstream billing.
    pub normalized: FactV2,
    /// Persisted exact quantity at scale 9, when the fact contributes a quantity.
    pub scaled_quantity: Option<i128>,
    /// Host mapping and billing period bound at admission.
    pub snapshot: AttributionSnapshot,
}

/// New source evidence or a versioned finality policy.
pub enum SourceRecord {
    /// Report a source's delivery state.
    Completeness(crate::SourceCompleteness),
    /// Pin immutable source selection and grace.
    Finality(crate::SourceFinalityContract),
}

/// Submit a source record through the usage command bus.
pub struct RecordUsageSource {
    /// Fresh cmd_ identity supplied by the host.
    pub id: billium_core::PrefixedUlid,
    /// Host intake time.
    pub received_at: billium_core::UtcTimestamp,
    /// Record to admit.
    pub record: SourceRecord,
}

/// Read a completeness frontier under a specific pinned contract version.
pub struct ReadCompleteness {
    /// Finality contract identity.
    pub contract_ref: String,
    /// Immutable version.
    pub version: u32,
}

mod aggregate;
pub use aggregate::*;
