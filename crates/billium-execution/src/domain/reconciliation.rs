use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::valid_reference;
use serde::{Deserialize, Serialize};

use super::PaymentAttempt;

/// Coverage required from first dispatch through the last possible authorized egress.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchWindow {
    /// Database time at the original transport claim.
    pub started_at: UtcTimestamp,
    /// Latest possible egress covered by the review.
    pub deadline: UtcTimestamp,
}

/// An independently verified provider certificate of no material effect.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AbsenceCertificate {
    /// Identity of the independently issued absence proof.
    pub certificate_ref: String,
    /// JCS digest of the complete independently verified provider certificate.
    pub certificate_digest: String,
    /// Frozen provider idempotency identity.
    pub attempt_ref: PrefixedUlid,
    /// Revision qualified for the original merchant.
    pub merchant_revision_ref: String,
    /// Original adapter qualification evidence.
    pub qualification_evidence_ref: String,
    /// Inclusive beginning of provider coverage.
    pub coverage_from: UtcTimestamp,
    /// Inclusive provider completeness watermark.
    pub coverage_through: UtcTimestamp,
    /// Exclusive expiry of this authority.
    pub expires_at: UtcTimestamp,
}

impl AbsenceCertificate {
    /// Apply the donor's inclusive coverage and exclusive expiry boundaries.
    pub fn covers(
        &self,
        attempt: &PaymentAttempt,
        window: &DispatchWindow,
        now: UtcTimestamp,
    ) -> bool {
        let merchant = &attempt.reservation.admission.merchant;
        valid_reference(&self.certificate_ref)
            && self.attempt_ref == attempt.attempt_ref
            && self.merchant_revision_ref == merchant.revision_ref
            && self.qualification_evidence_ref == merchant.qualification_evidence_ref
            && self.covers_window(window, now)
    }

    fn covers_window(&self, window: &DispatchWindow, now: UtcTimestamp) -> bool {
        self.coverage_from.inner() <= window.started_at.inner()
            && window.started_at.inner() <= window.deadline.inner()
            && window.deadline.inner() <= self.coverage_through.inner()
            && self.coverage_through.inner() <= now.inner()
            && now.inner() < self.expires_at.inner()
    }
}

/// A verified targeted lookup page. Items identify possible effects of this attempt.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconciliationPage {
    /// Cursor consumed by the authenticated report.
    pub cursor_in: Option<String>,
    /// Continuation cursor, absent on the last page.
    pub cursor_out: Option<String>,
    /// True only for an authenticated ambiguous or unavailable original lookup.
    pub ambiguous_lookup: bool,
    /// Ordered provider evidence references matching this attempt.
    pub item_refs: Vec<String>,
    /// Qualified proof issued for the original route, when available.
    pub certificate: Option<AbsenceCertificate>,
    /// Earliest permitted next recovery attempt.
    pub retry_at: UtcTimestamp,
}

/// Compare an archived provider page against the durable preceding review.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewPage {
    /// Frozen provider idempotency identity.
    pub attempt_ref: PrefixedUlid,
    /// Expected committed checkpoint, absent on the first page.
    pub previous_review: Option<PrefixedUlid>,
    /// Immutable scoped report in provider custody.
    pub archive_ref: String,
}

/// Current checkpoint for a worker resuming original-identity lookup.
pub struct ReadReconciliation(pub PrefixedUlid);

/// Durable disposition of one targeted recovery page.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairReceipt {
    /// Identity of the committed reconciliation decision.
    pub review_ref: PrefixedUlid,
    /// Frozen provider idempotency identity.
    pub attempt_ref: PrefixedUlid,
    /// Immutable scoped report in provider custody.
    pub archive_ref: String,
    /// Continuation cursor, absent on the last page.
    pub cursor_out: Option<String>,
    /// A completed ambiguous lookup permits a separate authorization request.
    pub replay_eligible: bool,
    /// At least one reviewed page contained possible financial material.
    pub has_material: bool,
    /// Identity of the independently issued absence proof.
    pub certificate_ref: Option<String>,
    /// Earliest permitted next recovery attempt.
    pub retry_at: Option<UtcTimestamp>,
}

/// Frozen original and the latest committed review under the scoped namespace.
pub struct ReconciliationState {
    /// Whether the persisted retry deadline has elapsed at the time of the read.
    pub retry_due: bool,
    /// Original request and its frozen routing identity.
    pub attempt: PaymentAttempt,
    /// Required coverage, unavailable for historical attempts lacking a window.
    pub window: Option<DispatchWindow>,
    /// Definitive outcome, absent while the attempt is unknown.
    pub outcome: Option<super::ProviderOutcome>,
    /// Most recent egress grant to retire before certifying absence.
    pub latest_replay: Option<ReplayAuthorization>,
    /// Latest durable review and continuation cursor.
    pub review: Option<RepairReceipt>,
}

/// Explicit operator request for one separately authorized replay of archived bytes.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayOriginal {
    /// Frozen provider idempotency identity.
    pub attempt_ref: PrefixedUlid,
    /// Identity of the committed reconciliation decision.
    pub review_ref: PrefixedUlid,
    /// Independent operator approval identity.
    pub approval_ref: String,
}

/// Single-use host grant bound to the historical bytes, attempt and current writer.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayAuthorization {
    /// Independent operator approval identity.
    pub approval_ref: String,
    /// Frozen provider idempotency identity.
    pub attempt_ref: PrefixedUlid,
    /// Current writer ticket verified by the host.
    pub writer_lease_ref: String,
    /// SHA-256 of the archived first-egress bytes.
    pub request_digest: String,
    /// Exclusive expiry of this authority.
    pub expires_at: UtcTimestamp,
}

impl ReconciliationPage {
    /// Compare a verified page with prior material and the entire original dispatch horizon.
    pub fn review(
        &self,
        original: &ReconciliationState,
        review_ref: PrefixedUlid,
        archive_ref: String,
        now: UtcTimestamp,
    ) -> Result<RepairReceipt, ProblemCode> {
        let prior = original.review.as_ref();
        if self.cursor_in.as_ref() != prior.and_then(|r| r.cursor_out.as_ref())
            || self
                .cursor_out
                .as_ref()
                .is_some_and(|c| !valid_reference(c) || Some(c) == self.cursor_in.as_ref())
            || !self.item_refs.iter().all(|r| valid_reference(r))
        {
            return Err(ProblemCode::ObservationConflict);
        }
        let has_material = prior.is_some_and(|r| r.has_material) || !self.item_refs.is_empty();
        let certificate = self.certificate.as_ref().filter(|cert| {
            original.attempt.operation.action != super::PaymentAction::Cancel
                && !has_material
                && self.cursor_out.is_none()
                && !self.ambiguous_lookup
                && original
                    .window
                    .as_ref()
                    .is_some_and(|w| cert.covers(&original.attempt, w, now))
        });
        Ok(RepairReceipt {
            review_ref,
            attempt_ref: original.attempt.attempt_ref.clone(),
            archive_ref,
            has_material,
            replay_eligible: self.ambiguous_lookup
                && !has_material
                && self.cursor_out.is_none()
                && self.certificate.is_none(),
            cursor_out: self.cursor_out.clone(),
            certificate_ref: certificate.map(|c| c.certificate_ref.clone()),
            retry_at: certificate.is_none().then_some(self.retry_at),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absence_covers_both_ends_and_expires_exclusively() {
        let start = "2026-12-01T00:00:00Z".parse().unwrap();
        let deadline = "2026-12-01T00:00:08Z".parse().unwrap();
        let expiry = "2026-12-01T00:00:09Z".parse().unwrap();
        let window = DispatchWindow {
            started_at: start,
            deadline,
        };
        let mut cert = AbsenceCertificate {
            certificate_ref: "proof".into(),
            certificate_digest: format!("sha256:{}", "aa".repeat(32)),
            attempt_ref: PrefixedUlid::from_parts("att", 0, 0, 1).unwrap(),
            merchant_revision_ref: "merchant-a".into(),
            qualification_evidence_ref: "qualification-a".into(),
            coverage_from: start,
            coverage_through: deadline,
            expires_at: expiry,
        };
        assert!(cert.covers_window(&window, deadline));
        assert!(!cert.covers_window(&window, expiry));
        assert!(!cert.covers_window(&window, start));
        cert.coverage_through = start;
        assert!(!cert.covers_window(&window, deadline));
        cert.coverage_through = deadline;
        cert.coverage_from = deadline;
        assert!(!cert.covers_window(&window, deadline));
    }
}
