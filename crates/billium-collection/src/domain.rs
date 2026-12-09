mod dunning;
pub use dunning::*;

use billium_core::{
    CurrencyCode, DecimalId, Money, PrefixedUlid, ProblemCode, UtcTimestamp, decimal_i64,
};
use billium_execution::{MerchantRevision, PaymentIntent};
use billium_platform::valid_reference;
use serde::{Deserialize, Serialize};

/// Execution origin reserved for collection authorizations.
pub const SOURCE_CONTEXT: &str = "collection";

/// Qualified saved-method usages from the Billium consent contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentPurpose {
    /// Scheduled recurring debit.
    RecurringCharge,
    /// Settle consumption charges.
    UsageSettlement,
    /// Retry an outstanding payment.
    DunningRetry,
    /// Explicit one-off use of the method.
    OneOffSavedMethod,
}

/// Host identity of a consent within the authenticated seller and environment.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConsentKey {
    /// Stable host consent reference.
    pub consent_ref: String,
    /// Owning billing account.
    pub billing_account_ref: String,
    /// Exact immutable consent version.
    pub consent_version: DecimalId,
}

/// Host ordering and cancellation fences.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConsentFence {
    /// Host evidence sequence.
    #[serde(with = "decimal_i64")]
    pub source_revision: i64,
    /// Host cancellation generation.
    #[serde(with = "decimal_i64")]
    pub cancellation_generation: i64,
}

impl ConsentFence {
    /// Check monotonic source evidence and cancellation generation.
    pub fn follows(self, old: Self) -> bool {
        self.source_revision >= old.source_revision
            && self.cancellation_generation >= old.cancellation_generation
    }
}

/// Immutable binding of a saved method and proof to a qualified merchant.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConsentBinding {
    /// Exact consent and account.
    pub key: ConsentKey,
    /// Customer owning both the method and obligation.
    pub customer_ref: String,
    /// Opaque saved-method reference resolved by the host.
    pub payment_method_ref: String,
    /// Qualified merchant account.
    pub merchant_account_ref: String,
    /// Qualified revision.
    pub merchant_revision_ref: String,
    /// Reference to the captured proof.
    pub evidence_ref: String,
    /// Canonical digest of the evidence.
    pub evidence_digest: String,
    /// Host ordering at binding.
    pub fence: ConsentFence,
    /// Optional expected predecessor.
    pub supersedes_consent_version: Option<DecimalId>,
    /// Allowed methods of invoking the consent.
    pub allowed_purposes: Vec<ConsentPurpose>,
    /// Allowed ISO currencies.
    pub allowed_currencies: Vec<CurrencyCode>,
    /// Upper bound per individual debit.
    pub per_charge_cap: Option<Money>,
    /// Upper bound for the UTC calendar month.
    pub per_period_cap: Option<Money>,
    /// Inclusive validity start.
    pub valid_from: UtcTimestamp,
    /// Exclusive validity end.
    pub valid_until: Option<UtcTimestamp>,
}

fn valid_digest(raw: &str) -> bool {
    raw.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}

// Saved-method and evidence references are opaque identifiers. Reject PAN-like
// digit runs and explicitly labelled card data before retaining the binding.
fn opaque_card_reference(value: &str) -> bool {
    let mut digits = 0;
    for byte in value.bytes() {
        match byte {
            b'0'..=b'9' => digits += 1,
            b' ' | b'-' => {}
            _ => digits = 0,
        }
        if digits >= 13 {
            return false;
        }
    }
    !value
        .to_ascii_lowercase()
        .split_inclusive([':', '='])
        .any(|segment| {
            segment.ends_with([':', '='])
                && segment[..segment.len() - 1]
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .filter(|s| !s.is_empty())
                    .next_back()
                    .is_some_and(|word| matches!(word, "pan" | "cvv" | "cvv2" | "cvc" | "cvc2"))
        })
}

impl ConsentBinding {
    /// Validate frozen evidence, terms and merchant identity.
    pub fn validate(&self, merchant: &MerchantRevision) -> Result<(), ProblemCode> {
        if ![
            &self.key.consent_ref,
            &self.key.billing_account_ref,
            &self.customer_ref,
            &self.payment_method_ref,
            &self.evidence_ref,
        ]
        .into_iter()
        .all(|value| valid_reference(value))
            || !opaque_card_reference(&self.payment_method_ref)
            || !opaque_card_reference(&self.evidence_ref)
            || !valid_digest(&self.evidence_digest)
            || !self.fence.follows(ConsentFence {
                source_revision: 0,
                cancellation_generation: 0,
            })
            || self
                .valid_until
                .is_some_and(|end| end.inner() <= self.valid_from.inner())
            || self.allowed_currencies.is_empty()
            || self.allowed_purposes.is_empty()
            || [self.per_charge_cap, self.per_period_cap]
                .into_iter()
                .flatten()
                .any(|cap| cap.minor <= 0)
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        for cap in [self.per_charge_cap, self.per_period_cap]
            .into_iter()
            .flatten()
        {
            if !self.allowed_currencies.contains(&cap.currency) {
                return Err(ProblemCode::MoneyCurrencyMismatch);
            }
        }
        if let (Some(charge), Some(period)) = (self.per_charge_cap, self.per_period_cap) {
            if charge.currency != period.currency {
                return Err(ProblemCode::MoneyCurrencyMismatch);
            }
            if charge.minor > period.minor {
                return Err(ProblemCode::ValidationInvalid);
            }
        }
        if self.merchant_account_ref != merchant.account_ref
            || self.merchant_revision_ref != merchant.revision_ref
        {
            return Err(ProblemCode::AuthDenied);
        }
        Ok(())
    }

    /// Check the next immutable binding against the active predecessor.
    pub fn supersede(&self, previous: &Self) -> Result<(), ProblemCode> {
        if self.key.billing_account_ref != previous.key.billing_account_ref
            || self.customer_ref != previous.customer_ref
        {
            return Err(ProblemCode::AuthDenied);
        }
        let merchant_changed = self.merchant_account_ref != previous.merchant_account_ref
            || self.merchant_revision_ref != previous.merchant_revision_ref;
        if self.key.consent_version <= previous.key.consent_version
            || !self.fence.follows(previous.fence)
            || self
                .supersedes_consent_version
                .is_some_and(|v| v != previous.key.consent_version)
            || (merchant_changed
                && (self.evidence_ref == previous.evidence_ref
                    || self.evidence_digest == previous.evidence_digest))
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }

    /// Check the exact amount, including amounts already committed against the cap.
    pub fn permits(
        &self,
        purpose: ConsentPurpose,
        amount: Money,
        committed: i64,
        at: UtcTimestamp,
    ) -> Result<(), ProblemCode> {
        if amount.minor <= 0
            || !self.allowed_purposes.contains(&purpose)
            || !self.allowed_currencies.contains(&amount.currency)
            || at.inner() < self.valid_from.inner()
            || self
                .valid_until
                .is_some_and(|end| at.inner() >= end.inner())
            || self
                .per_charge_cap
                .is_some_and(|cap| cap.currency != amount.currency || cap.minor < amount.minor)
            || self.per_period_cap.is_some_and(|cap| {
                cap.currency != amount.currency
                    || i128::from(cap.minor) < i128::from(committed) + i128::from(amount.minor)
            })
        {
            return Err(ProblemCode::OperationFinancialHold);
        }
        Ok(())
    }
}

/// Donor tombstone causes. Both permanently close the consent reference.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TombstoneKind {
    /// Revocation by the consent owner.
    ConsentRevoked,
    /// Cancellation reported by the host.
    HostCancelled,
}

/// Durable host revocation evidence.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RevokeConsent {
    /// Account and active consent version to tombstone.
    pub key: ConsentKey,
    /// Current host ordering.
    pub fence: ConsentFence,
    /// Optional compare-and-set guard revision.
    pub expected_guard_revision: Option<DecimalId>,
    /// Host reason identifier.
    pub reason: String,
    /// Digest of the authenticated evidence.
    pub evidence_digest: String,
    /// Permanent tombstone classification.
    pub kind: TombstoneKind,
}

impl RevokeConsent {
    /// Check revocation evidence against the existing guard.
    pub fn validate(&self, revision: i64, previous: ConsentFence) -> Result<(), ProblemCode> {
        if self
            .expected_guard_revision
            .is_some_and(|expected| expected.get() != revision)
        {
            return Err(ProblemCode::IdempotencyConflict);
        }
        if !self.fence.follows(previous)
            || !valid_reference(&self.reason)
            || !valid_digest(&self.evidence_digest)
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }
}

/// Immutable collection authorization for execution and ledger settlement.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionAuthorization {
    /// Durable authorization identity.
    pub id: PrefixedUlid,
    /// Binding and version used to approve the charge.
    pub key: ConsentKey,
    /// Debt being collected.
    pub obligation_ref: String,
    /// Qualification used to approve the debit.
    pub purpose: ConsentPurpose,
    /// Exact authorized execution terms.
    pub intent: PaymentIntent,
    /// Guard revision at issuance.
    pub guard_revision: DecimalId,
    /// Financial activation epoch at issuance.
    pub session_epoch: DecimalId,
}

/// Immutable routing retained for original-owner refunds.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OriginalRefundRoute {
    /// Original execution reservation.
    pub reservation_ref: PrefixedUlid,
    /// Original consent-backed charge authorization.
    pub authorization_ref: PrefixedUlid,
    /// Original merchant and its qualified execution route.
    pub merchant: MerchantRevision,
}
