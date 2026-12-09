use billium_core::{DecimalId, ProblemCode, UtcTimestamp};
use billium_ledger::RecordObligation;
use billium_platform::{
    AppliedCommand, FinancialCommand, JsonObject, OperationClass, OutboxEvent, valid_reference,
};
use billium_rating::{RatingRun, rerate_usage};
use billium_schedule::{CorrectOccurrenceUsage, CorrectionOutcome, OccurrenceCorrection};
use sha2::{Digest, Sha256};

use super::super::{
    control_receipt::with_prefix,
    financial_runner::admit_modules,
    rating::{correction_usage, load_run},
    receipt::unavailable,
    receivables::{credit_usage, write_linked_ledger},
    usage::decode,
};
use super::{event, lock, occurrence, revision, sponsored_slot};
use crate::{TenantScope, TenantTx};

const APPLIED: &str = "rating.correction.applied.v1";

pub(super) async fn apply(
    tx: &mut TenantTx,
    scope: &TenantScope,
    cmd: &FinancialCommand,
    at: UtcTimestamp,
) -> Result<AppliedCommand, ProblemCode> {
    let input: CorrectOccurrenceUsage = cmd.input().decode()?;
    if !valid_reference(&input.occurrence_ref) || input.expected_basis_ref.prefix() != "rat" {
        return Err(ProblemCode::ValidationInvalid);
    }

    lock(tx, scope, "usage-correction", &input.occurrence_ref).await?;
    let (_, original) = occurrence::existing(tx, &input.occurrence_ref)
        .await?
        .ok_or(ProblemCode::ReferenceUnknown)?;
    let duplicate: Option<(String, String)> = sqlx::query_as(
        "SELECT input_digest,body FROM billium_schedule_usage_correction
         WHERE occurrence_ref=$1 AND snapshot_ref=$2",
    )
    .bind(&input.occurrence_ref)
    .bind(input.usage.snapshot_ref.as_str())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    if let Some((digest, body)) = duplicate {
        if digest != cmd.digest() {
            return Err(ProblemCode::IdempotencyConflict);
        }
        return applied(&decode(&body)?, Vec::new());
    }

    let head: Option<String> = sqlx::query_scalar(
        "SELECT body FROM billium_schedule_usage_correction WHERE occurrence_ref=$1
         ORDER BY revision DESC LIMIT 1",
    )
    .bind(&input.occurrence_ref)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    let head: Option<OccurrenceCorrection> = head.as_deref().map(decode).transpose()?;
    let predecessor = head
        .as_ref()
        .map_or(&original.rated_basis_ref, |h| &h.corrected_basis_ref);
    if predecessor != &input.expected_basis_ref {
        return Err(ProblemCode::IdempotencyConflict);
    }
    let previous = load_run(tx, predecessor)
        .await?
        .ok_or(ProblemCode::LookupUnavailable)?;
    let slot_component = sponsored_slot::validate_correction(tx, &original, &input.usage).await?;
    let usage = correction_usage(tx, scope, &previous, &input.usage).await?;
    let (corrected, delta) = rerate_usage(&previous, with_prefix(cmd.id(), "rat")?, usage)?;

    let next = head
        .as_ref()
        .map_or(0, |h| h.correction_revision.get())
        .checked_add(1)
        .ok_or(ProblemCode::ValidationInvalid)?;
    let hash = format!(
        "{:x}",
        Sha256::digest(format!("{}#{next}", input.occurrence_ref))
    );
    let mut booking = OccurrenceCorrection {
        correction_ref: format!("corr_{}", &hash[..48]),
        occurrence_ref: input.occurrence_ref,
        correction_revision: DecimalId::new(next).map_err(|_| ProblemCode::ValidationInvalid)?,
        original_basis_ref: original.rated_basis_ref.clone(),
        predecessor_basis_ref: predecessor.clone(),
        corrected_basis_ref: corrected.run_ref.clone(),
        service_period: original.period.service_period,
        source_digest: input.usage.snapshot_digest,
        rated_digest: corrected.rated_digest.clone(),
        delta,
        outcome: CorrectionOutcome::None,
    };
    let mut events = Vec::new();
    if delta.gross.minor != 0 {
        admit_modules(tx, &["ledger"], OperationClass::NewIntent).await?;
        if delta.gross.minor > 0 {
            let component = match slot_component {
                Some(component) => component,
                None => {
                    revision::load(tx, &original.schedule_ref, Some(original.schedule_revision))
                        .await?
                        .ok_or(ProblemCode::LookupUnavailable)?
                        .1
                        .terms
                        .component
                }
            };
            let obligation_ref = with_prefix(cmd.id(), "obl")?;
            let obligation = RecordObligation {
                obligation_ref: obligation_ref.to_string(),
                billing_account_ref: component.billing_account_ref,
                basis_ref: format!("rating:{}", corrected.run_ref),
                customer_ref: component.customer_ref,
                component_ref: component.component_ref,
                terms_digest: corrected.basis_digest.clone(),
                price_version_ref: Some(occurrence::price_version_ref(tx, &corrected).await?),
                tax_snapshot_ref: corrected
                    .basis
                    .components
                    .first()
                    .map(|component| component.input.tax.snapshot_ref.clone()),
                money: delta.gross,
                due_policy: None,
            };
            events = write_linked_ledger(tx, cmd, &obligation, at).await?.events;
            booking.outcome = CorrectionOutcome::Obligation { obligation_ref };
        } else {
            let mode = input.credit_mode.ok_or(ProblemCode::ValidationInvalid)?;
            let account = &corrected.basis.occurrence.billing_account_ref;
            let (credit_note_ref, effect) =
                credit_usage(tx, cmd, &booking, account, mode, at).await?;
            events = effect.events;
            booking.outcome = CorrectionOutcome::CreditNote { credit_note_ref };
        }
    }

    insert(
        tx,
        cmd,
        &original,
        input.usage.snapshot_ref.as_str(),
        &booking,
        &corrected,
    )
    .await?;
    let mut result = applied(&booking, events)?;
    result
        .events
        .push(event(cmd, at, 1, APPLIED, result.body.clone())?);
    Ok(result)
}

fn applied(
    booking: &OccurrenceCorrection,
    events: Vec<OutboxEvent>,
) -> Result<AppliedCommand, ProblemCode> {
    Ok(AppliedCommand {
        class: "rating.correction.applied".into(),
        body: JsonObject::encode(&serde_json::json!({
            "receiptRef": booking.correction_ref,
            "correction": booking,
        }))?,
        events,
    })
}

async fn insert(
    tx: &mut TenantTx,
    cmd: &FinancialCommand,
    original: &billium_schedule::Occurrence,
    snapshot: &str,
    booking: &OccurrenceCorrection,
    run: &RatingRun,
) -> Result<(), ProblemCode> {
    sqlx::query(
        "INSERT INTO billium_schedule_usage_correction
          (id, occurrence_id, occurrence_ref, revision, receipt_id, snapshot_ref, input_digest, body, rated_body)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(run.run_ref.as_str())
    .bind(original.id.as_str())
    .bind(&booking.occurrence_ref)
    .bind(booking.correction_revision.get())
    .bind(cmd.id().as_str())
    .bind(snapshot)
    .bind(cmd.digest())
    .bind(JsonObject::encode(booking)?.canonical()?)
    .bind(JsonObject::encode(run)?.canonical()?)
    .execute(tx.conn())
    .await
    .map_err(unavailable)?;
    Ok(())
}

pub(super) async fn read(
    tx: &mut TenantTx,
    reference: &str,
) -> Result<Vec<OccurrenceCorrection>, ProblemCode> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT body FROM billium_schedule_usage_correction WHERE occurrence_ref=$1 ORDER BY revision",
    )
    .bind(reference)
    .fetch_all(tx.conn())
    .await
    .map_err(unavailable)?;
    rows.iter().map(|body| decode(body)).collect()
}
