use billium_core::{Money, ProblemCode, UtcTimestamp};
use billium_ledger::{CreditNoteLine, CreditNoteMode, IssueCreditNote};
use billium_platform::{AppliedCommand, FinancialCommand};
use billium_schedule::OccurrenceCorrection;

use super::{unavailable, write_linked_ledger};
use crate::TenantTx;

pub(in crate::adapters) async fn credit_usage(
    tx: &mut TenantTx,
    cmd: &FinancialCommand,
    booking: &OccurrenceCorrection,
    account: &str,
    mode: CreditNoteMode,
    at: UtcTimestamp,
) -> Result<(String, AppliedCommand), ProblemCode> {
    let money = Money::new(
        booking
            .delta
            .gross
            .minor
            .checked_neg()
            .ok_or(ProblemCode::ValidationInvalid)?,
        booking.delta.gross.currency,
    );
    // One issued line can fund the credit. Use its frozen rated basis to prove
    // membership in the occurrence's original or supplemental obligations.
    let (obligation_ref, invoice_ref): (String, String) = sqlx::query_as(
        "SELECT o.obligation_ref,i.invoice_ref FROM billium_obligation o
         JOIN billium_invoice_line l ON l.obligation_id=o.id
         JOIN billium_invoice i ON i.id=l.invoice_id
         WHERE o.billing_account_ref=$1 AND o.currency=$2 AND i.status<>'draft'
           AND (o.basis_ref='rating:'||$3 OR o.basis_ref IN (
               SELECT 'rating:'||c.id FROM billium_schedule_usage_correction c
               WHERE c.occurrence_ref=$4 AND c.body::jsonb#>>'{outcome,state}'='obligation'))
           AND o.open_minor + CASE WHEN $5 THEN o.allocated_minor ELSE 0 END >= $6
         ORDER BY o.id LIMIT 1 FOR UPDATE OF o",
    )
    .bind(account)
    .bind(money.currency.as_str())
    .bind(booking.original_basis_ref.as_str())
    .bind(&booking.occurrence_ref)
    .bind(matches!(mode, CreditNoteMode::ReverseAllocations))
    .bind(money.minor)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::AllocationExceedsOpen)?;

    let credit_note_ref = format!("rating:{}", booking.correction_ref);
    let note = IssueCreditNote {
        billing_account_ref: account.into(),
        credit_note_ref: credit_note_ref.clone(),
        invoice_ref,
        mode,
        lines: vec![CreditNoteLine {
            obligation_ref,
            money,
        }],
        reason: "late_usage".into(),
        legal_document_ref: None,
    };
    Ok((
        credit_note_ref,
        write_linked_ledger(tx, cmd, &note, at).await?,
    ))
}
