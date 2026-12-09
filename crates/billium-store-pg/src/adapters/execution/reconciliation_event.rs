use super::with_prefix;
use crate::TenantScope;
use billium_core::{Money, MoneyWire, ProblemCode, scan_json_strict};
use billium_execution::{AbsenceCertificate, PaymentAction, PaymentAttempt};
use billium_platform::{FinancialCommand, JsonObject, OutboxEvent};
use serde_json::json;

/// Port of OutcomeEmitter::emitCertifiedNoEffect for the first terminal attempt revision.
pub(super) fn certified_event(
    cmd: &FinancialCommand,
    scope: &TenantScope,
    original: &PaymentAttempt,
    cert: &AbsenceCertificate,
) -> Result<OutboxEvent, ProblemCode> {
    if !billium_ledger::valid_digest(&cert.certificate_digest) {
        return Err(ProblemCode::ObservationConflict);
    }
    let op = &original.operation;
    let root = &original.reservation;
    let merchant = &root.admission.merchant;
    let kind = match op.action {
        PaymentAction::Execute => "charge",
        PaymentAction::Authorize => "authorize",
        PaymentAction::Capture => "capture",
        PaymentAction::Void => "void_authorization",
        PaymentAction::Refund => "refund",
        PaymentAction::Cancel => return Err(ProblemCode::CapabilityUnsupported),
    };
    let (topic, payload) = if matches!(op.action, PaymentAction::Capture | PaymentAction::Void) {
        let topic = "payment.effect.outcome.v1";
        let zero = json!(MoneyWire(Money::new(0, op.money.currency)));
        let mut payload = json!({"schema":topic,"installationRef":scope.installation,"environment":scope.environment,
            "sellerRef":scope.seller,"operationRef":op.operation_ref,"originalOperationRef":root.intent.operation_ref,
            "operationKind":kind,"revision":1,"status":"failed-terminal","money":MoneyWire(op.money),
            "effectTotal":zero["amount"],"bindingRevision":merchant.revision_ref,"merchantAccountRef":merchant.account_ref,
            "providerEvidenceRef":cert.certificate_ref,"occurredAt":cert.coverage_through});
        payload["digest"] = scan_json_strict(payload.to_string().as_bytes())
            .and_then(|v| v.envelope_digest("digest"))
            .map_err(|_| ProblemCode::ValidationInvalid)?
            .into();
        (topic, payload)
    } else {
        (
            "payment.certified_no_effect.v1",
            json!({"operationRef":op.operation_ref,"rootOperationRef":root.intent.operation_ref,
            "operationKind":kind,"revision":1,"status":"failed-terminal","requested":MoneyWire(op.money),
            "bindingRevision":merchant.revision_ref,"merchantAccountRef":merchant.account_ref,
            "providerReference":original.attempt_ref,"certificateRef":cert.certificate_ref,
            "certificateDigest":cert.certificate_digest,"coverageThrough":cert.coverage_through}),
        )
    };
    Ok(OutboxEvent {
        id: with_prefix(cmd.id(), "evt")?,
        topic: topic.into(),
        occurred_at: cert.coverage_through,
        payload: JsonObject::encode(&payload)?,
    })
}
