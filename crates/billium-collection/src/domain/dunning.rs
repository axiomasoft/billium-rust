use billium_core::{DecimalId, Money, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::valid_reference;
use jiff::SignedDuration;
use serde::{Deserialize, Serialize};

/// Immutable version of the reminder policy.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DunningPolicy {
    /// Stable family identity across revisions.
    pub policy_ref: String,
    /// Published family revision.
    pub version: DecimalId,
    /// Minimum collectible balance in the obligation's currency.
    pub minimum_outstanding: Money,
    /// Maximum seconds from the ledger's collection eligibility instant.
    pub recovery_horizon_seconds: u32,
    /// Ordered collection steps, numbered from one.
    pub steps: Vec<DunningPolicyStep>,
}

/// One scheduled customer notification.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DunningPolicyStep {
    /// Delay in seconds from eligibility or the prior delivery.
    pub delay_seconds: u32,
    /// Host template identity.
    pub template_ref: String,
    /// Frozen host template revision.
    pub template_revision: String,
    /// Delivery channel.
    pub channel: NotificationChannel,
}

/// Supported transport lanes from the collection notification contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationChannel {
    /// Email.
    Email,
    /// SMS.
    Sms,
    /// Host-defined webhook delivery.
    Webhook,
    /// Device push notification.
    Push,
    /// Delivery through the host application.
    InApp,
}

/// Current dunning state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DunningStatus {
    /// Waiting for a scheduled action.
    Open,
    /// Operator stopped scheduling.
    Paused,
    /// The policy has no further scheduled actions.
    Exhausted,
    /// An operator permanently stopped scheduling.
    Cancelled,
}

/// Case snapshot pinned to one policy version.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DunningCase {
    /// Stable case identifier.
    pub case_ref: PrefixedUlid,
    /// Obligation used to determine current eligibility.
    pub obligation_ref: String,
    /// Pinned policy version identifier.
    pub policy_version_ref: PrefixedUlid,
    /// Compare-and-set revision.
    pub revision: DecimalId,
    /// Scheduling state.
    pub status: DunningStatus,
    /// Current step number, one based.
    pub step_no: u32,
    /// Anchor for the recovery horizon.
    pub eligible_at: UtcTimestamp,
    /// Earliest instant for the current step.
    pub next_attempt_at: Option<UtcTimestamp>,
}

/// Allowed privileged interventions on idle cases.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ManualOverride {
    /// Suspend scheduling.
    PauseCase,
    /// Restore the previous schedule.
    ResumeCase,
    /// Replace the due time for the current step.
    RescheduleNextAttempt {
        /// New scheduled instant.
        #[serde(rename = "nextAttemptAt")]
        at: UtcTimestamp,
    },
    /// Permanently stop scheduling.
    CancelCase,
}

impl DunningPolicy {
    /// Check bounds and opaque references before publication.
    pub fn validate(&self) -> Result<(), ProblemCode> {
        if !valid_reference(&self.policy_ref)
            || self.minimum_outstanding.minor <= 0
            || self.recovery_horizon_seconds == 0
            || !(1..=100).contains(&self.steps.len())
            || self.steps.iter().any(|step| {
                step.delay_seconds > self.recovery_horizon_seconds
                    || !valid_reference(&step.template_ref)
                    || !valid_reference(&step.template_revision)
            })
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(())
    }

    /// Validate the ledger's actual balance before scheduling a new action.
    pub fn check_balance(&self, balance: Money) -> Result<(), ProblemCode> {
        if balance.currency != self.minimum_outstanding.currency {
            return Err(ProblemCode::MoneyCurrencyMismatch);
        }
        if balance.minor < self.minimum_outstanding.minor {
            return Err(ProblemCode::OperationFinancialHold);
        }
        Ok(())
    }

    /// Get a step by its business number.
    pub fn step(&self, step_no: u32) -> Option<&DunningPolicyStep> {
        self.steps.get(step_no.checked_sub(1)? as usize)
    }

    /// Schedule the specified step within the original recovery horizon.
    pub fn schedule(
        &self,
        step_no: u32,
        anchor: UtcTimestamp,
        eligible_at: UtcTimestamp,
    ) -> Result<Option<UtcTimestamp>, ProblemCode> {
        let Some(step) = self.step(step_no) else {
            return Ok(None);
        };
        let next = add_seconds(anchor, step.delay_seconds)?;
        Ok((next.inner() <= self.deadline(eligible_at)?.inner()).then_some(next))
    }

    /// Last admissible instant for a new action.
    pub fn deadline(&self, eligible_at: UtcTimestamp) -> Result<UtcTimestamp, ProblemCode> {
        add_seconds(eligible_at, self.recovery_horizon_seconds)
    }
}

impl DunningCase {
    /// Reject edits to an outdated case snapshot.
    pub fn expect_revision(&self, expected: DecimalId) -> Result<(), ProblemCode> {
        if self.revision != expected {
            return Err(ProblemCode::IdempotencyConflict);
        }
        Ok(())
    }

    /// Apply a privileged transition while no step is in flight.
    pub fn intervene(
        &mut self,
        action: ManualOverride,
        policy: &DunningPolicy,
        at: UtcTimestamp,
    ) -> Result<(), ProblemCode> {
        match (self.status, action) {
            (DunningStatus::Open, ManualOverride::PauseCase) => {
                self.status = DunningStatus::Paused;
            }
            (DunningStatus::Paused, ManualOverride::ResumeCase) => {
                self.status = DunningStatus::Open;
            }
            (DunningStatus::Open | DunningStatus::Paused, ManualOverride::CancelCase) => {
                self.status = DunningStatus::Cancelled;
                self.next_attempt_at = None;
            }
            (
                DunningStatus::Open | DunningStatus::Paused,
                ManualOverride::RescheduleNextAttempt { at: next },
            ) => {
                if next.inner() < at.inner().max(self.eligible_at.inner())
                    || next.inner() > policy.deadline(self.eligible_at)?.inner()
                {
                    return Err(ProblemCode::ValidationInvalid);
                }
                self.next_attempt_at = Some(next);
            }
            _ => return Err(ProblemCode::OperationFinancialHold),
        }
        Ok(())
    }
}

/// Add elapsed seconds while preserving the canonical UTC timestamp profile.
pub fn add_seconds(at: UtcTimestamp, seconds: u32) -> Result<UtcTimestamp, ProblemCode> {
    let next = at
        .inner()
        .checked_add(SignedDuration::from_secs(i64::from(seconds)))
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    format!("{next:.6}")
        .parse()
        .map_err(|_| ProblemCode::ValidationInvalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_delay_must_fit_the_original_horizon() -> Result<(), Box<dyn std::error::Error>> {
        let eligible: UtcTimestamp = "2026-11-20T01:00:00Z".parse()?;
        let policy = DunningPolicy {
            policy_ref: "reminders".into(),
            version: DecimalId::new(1)?,
            minimum_outstanding: Money::new(1, "RUB".parse()?),
            recovery_horizon_seconds: 600,
            steps: vec![DunningPolicyStep {
                delay_seconds: 60,
                template_ref: "dunning_reminder".into(),
                template_revision: "v1".into(),
                channel: NotificationChannel::Email,
            }],
        };
        policy.validate()?;
        assert_eq!(
            policy
                .schedule(1, eligible, eligible)?
                .map(|at| at.to_string()),
            Some("2026-11-20T01:01:00.000000Z".into())
        );
        assert_eq!(
            policy.schedule(1, add_seconds(eligible, 600)?, eligible)?,
            None
        );
        Ok(())
    }
}
