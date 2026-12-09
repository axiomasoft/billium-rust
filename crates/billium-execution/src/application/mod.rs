use crate::{MerchantRevision, PaymentIntent, WriterLease};
use billium_core::{Money, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::valid_reference;
use serde::{Deserialize, Serialize};

/// Privileged installation or rotation of a namespace's payment account.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisterMerchant {
    /// Expected previous revision, absent on initial setup.
    pub previous_revision_ref: Option<String>,
    /// New qualified revision.
    pub merchant: MerchantRevision,
    /// Total authorized capacity, including existing holds.
    pub capacity: Money,
}

/// Candidate receipt and trusted audit time accompanying a host command.
pub struct ExecutionCommand<C> {
    /// Candidate command identity.
    pub id: PrefixedUlid,
    /// Injected instant of receipt.
    pub at: UtcTimestamp,
    /// Economic or registry input.
    pub input: C,
}

/// Verify the installed revision still matches the host evidence under the row lock.
pub fn verify_lease(
    lease: &WriterLease,
    merchant: &MerchantRevision,
    intent: &PaymentIntent,
    owner: &str,
    epoch: i64,
    now: UtcTimestamp,
) -> Result<(), ProblemCode> {
    if lease.owner_session_ref != owner
        || lease.authority_epoch.get() != epoch
        || !valid_reference(&lease.lease_ref)
        || lease.expires_at.inner() <= now.inner()
    {
        return Err(ProblemCode::RecoveryRequired);
    }
    if merchant != &lease.merchant || merchant.revision_ref != intent.merchant_revision_ref {
        return Err(ProblemCode::CapabilityUnsupported);
    }
    Ok(())
}

/// Hold a positive exact amount from the locked capacity balance.
pub fn reserve_capacity(available: Money, request: Money) -> Result<i64, ProblemCode> {
    if available.currency != request.currency {
        return Err(ProblemCode::MoneyCurrencyMismatch);
    }
    if request.minor <= 0 {
        return Err(ProblemCode::ValidationInvalid);
    }
    if request.minor > available.minor {
        return Err(ProblemCode::AuthorizationCapacityExceeded);
    }
    Ok(available.minor - request.minor)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_last_minor_is_available_once() {
        let rub = "RUB".parse().expect("currency");
        let request = Money::new(100, rub);
        let rest = reserve_capacity(request, request).expect("exact amount");
        assert_eq!(rest, 0);
        assert_eq!(
            reserve_capacity(Money::new(rest, rub), Money::new(1, rub)),
            Err(ProblemCode::AuthorizationCapacityExceeded)
        );
    }
}

/// Candidate IDs for the pre-egress claim and post-egress outcome receipts.
pub struct DispatchPayment {
    /// Requested provider operation and trusted time.
    pub command: ExecutionCommand<crate::ProviderOperation>,
    /// Independent candidate for outcome persistence.
    pub outcome_id: PrefixedUlid,
}

mod fiscal;
pub use fiscal::*;
