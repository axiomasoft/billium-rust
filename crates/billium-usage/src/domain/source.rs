use billium_core::ProblemCode;
use billium_platform::valid_reference;
use serde::{Deserialize, Serialize};

/// Source assertions about delivery for a half-open range.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompletenessStatus {
    /// Delivery is complete.
    Complete,
    /// Delivery is expected later.
    Delayed,
    /// A range needs repair or replay.
    Gap,
    /// A range was dropped.
    Dropped,
    /// A range can no longer be replayed from its original store.
    RetentionExpired,
}

/// Immutable source completeness evidence. Sequences can arrive out of order.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceCompleteness {
    /// Source authority.
    pub source_ref: String,
    /// Evidence sequence, following the original digest shape.
    pub evidence_seq: i64,
    /// Delivery state.
    pub status: CompletenessStatus,
    /// Inclusive range start in microseconds.
    pub range_start_micros: i64,
    /// Exclusive range end in microseconds.
    pub range_end_micros: i64,
    /// Source watermark in microseconds.
    pub watermark_micros: i64,
    /// Repair evidence when a range is unavailable.
    pub repair_or_replay_ref: Option<String>,
    /// Original evidence digest.
    pub evidence_digest: String,
}

impl SourceCompleteness {
    /// Validate the evidence shape and verify its canonical digest.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        if !valid_reference(&self.source_ref)
            || self.evidence_seq < 1
            || self.range_start_micros >= self.range_end_micros
            || (!matches!(
                self.status,
                CompletenessStatus::Complete | CompletenessStatus::Delayed
            ) && self
                .repair_or_replay_ref
                .as_deref()
                .is_none_or(|r| !valid_reference(r)))
            || self.evidence_digest != crate::digest(self, "evidenceDigest")?
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

/// Policy for evidence received after finality.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LatePolicy {
    /// Accept an adjustment.
    AcceptAdjust,
    /// Reject.
    Reject,
    /// Require review.
    ManualReview,
}

/// Immutable source selection and grace policy used to read a completeness frontier.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceFinalityContract {
    /// Finality contract identity.
    pub contract_ref: String,
    /// Policy version.
    pub version: u32,
    /// Sources required for finality.
    pub required_sources: Vec<String>,
    /// Grace interval in microseconds.
    pub late_grace_micros: i64,
    /// Policy after finality.
    pub post_final_policy: LatePolicy,
    /// Whether finality can be reopened.
    pub reopen_allowed: bool,
}

impl SourceFinalityContract {
    /// Validate the policy and canonicalize its set of sources.
    pub fn validate(&mut self) -> Result<(), ProblemCode> {
        if !valid_reference(&self.contract_ref)
            || self.version == 0
            || self.required_sources.is_empty()
            || self
                .required_sources
                .iter()
                .any(|source| !valid_reference(source))
            || self.late_grace_micros < 0
            || (self.reopen_allowed && self.post_final_policy != LatePolicy::AcceptAdjust)
        {
            return Err(ProblemCode::PolicyUnknown);
        }
        self.required_sources.sort_unstable();
        self.required_sources.dedup();
        Ok(())
    }
}

/// A reproducible view of source evidence for one finality contract.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletenessFrontier {
    /// Contract that selected the sources.
    pub contract: SourceFinalityContract,
    /// Evidence in source and sequence order.
    pub evidence: Vec<SourceCompleteness>,
    /// Canonical evidence digest.
    pub digest: String,
}
