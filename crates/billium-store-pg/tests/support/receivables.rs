use billium_core::{PrefixedUlid, ProblemCode};
use billium_platform::{CommandReceipt, JsonObject, ReceiptResult};
use billium_store_pg::{AdoptedSession, FinancialContext, TenantScope};

pub(super) fn id(n: u64) -> Result<PrefixedUlid, billium_core::UlidError> {
    PrefixedUlid::from_parts("cmd", 0, 0, n)
}

pub(super) fn accepted(receipt: &CommandReceipt) -> Result<&JsonObject, ProblemCode> {
    match &receipt.result {
        ReceiptResult::Accepted { body, .. } => Ok(body),
        ReceiptResult::Refused(refusal) => Err(refusal.problem),
    }
}

pub(super) fn context(scope: &TenantScope) -> Result<FinancialContext, billium_core::MoneyError> {
    Ok(FinancialContext {
        scope: scope.clone(),
        session: Some(AdoptedSession {
            scope: scope.clone(),
            owner_session_ref: "owner-1".into(),
            deployment_generation: 1,
            attachment_generation: 1,
            authority_epoch: 1,
            expires_at: "2099-12-01T00:00:00Z".parse()?,
            epoch: 1,
            certificate: "certificate:1".into(),
        }),
    })
}
