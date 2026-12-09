use billium_core::{ProblemCode, UtcTimestamp};
use billium_ledger::{ReallocatePayment, ReallocationMode};
use billium_platform::{AppliedCommand, FinancialCommand, JsonObject, valid_reference};
use serde_json::{Value, json};
use sqlx::Row;

use super::{Mutation, allocations::Posting, event, part_id, unavailable, write_error};
use crate::TenantTx;

/// A credit note frees placements on its target; a refund frees them on its charge.
pub(super) enum ReleaseScope<'a> {
    Obligation(&'a str),
    Payment(&'a str),
}

pub(super) struct Release<'a> {
    pub(super) cmd: &'a FinancialCommand,
    pub(super) reference: &'a str,
    pub(super) at: UtcTimestamp,
    pub(super) parts: i32,
}
impl Release<'_> {
    pub(super) async fn apply(
        &mut self,
        tx: &mut TenantTx,
        scope: ReleaseScope<'_>,
        mut needed: i64,
        cause: &str,
    ) -> Result<Vec<Value>, ProblemCode> {
        let (payment, obligation) = match scope {
            ReleaseScope::Obligation(o) => (None, Some(o)),
            ReleaseScope::Payment(p) => (Some(p), None),
        };
        let rows=sqlx::query("SELECT a.*,o.obligation_ref FROM billium_allocation a JOIN billium_obligation o ON o.id=a.obligation_id
            WHERE (a.obligation_id=$1 OR a.payment_id=$2) AND a.placed_minor>0
            AND NOT EXISTS(SELECT FROM billium_allocation r WHERE r.reverses_id=a.id) ORDER BY a.posted_seq DESC")
            .bind(obligation).bind(payment).fetch_all(tx.conn()).await.map_err(unavailable)?;
        let mut reversals = Vec::new();
        for row in rows {
            if needed == 0 {
                break;
            }
            let amount: i64 = row.try_get("placed_minor").map_err(unavailable)?;
            let released = amount.min(needed);
            let posting = Posting::reverse(&row, amount - released)?;
            self.parts = self
                .parts
                .checked_add(1)
                .ok_or(ProblemCode::ValidationInvalid)?;
            let entry = format!("{}#{}", self.reference, self.parts);
            reversals.push(
                posting
                    .record(tx, self.cmd, &entry, self.parts, cause, self.at)
                    .await?,
            );
            needed -= released;
        }
        if needed != 0 {
            return Err(ProblemCode::AllocationExceedsOpen);
        }
        Ok(reversals)
    }
}

impl Mutation for ReallocatePayment {
    const KIND: &'static str = "ledger.reallocation";
    fn business_ref(&self) -> Result<String, ProblemCode> {
        if self.policy_version != "refund/1" {
            return Err(ProblemCode::PolicyUnknown);
        }
        if self.refunded_minor <= 0
            || !valid_reference(&self.payment_ref)
            || !valid_reference(&self.source_authority)
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(self.receipt_ref())
    }
    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let payment: String = sqlx::query_scalar(
            "SELECT id FROM billium_observed_payment
            WHERE source_authority=$1 AND operation_ref=$2 AND parent_id IS NULL",
        )
        .bind(&self.source_authority)
        .bind(&self.payment_ref)
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .ok_or(ProblemCode::ReferenceUnknown)?;
        // Lock potential targets in posting order before reading the current refund basis.
        sqlx::query(
            "SELECT o.id FROM billium_obligation o WHERE EXISTS(SELECT FROM billium_allocation a
            WHERE a.obligation_id=o.id AND a.payment_id=$1) ORDER BY o.id FOR UPDATE",
        )
        .bind(&payment)
        .fetch_all(tx.conn())
        .await
        .map_err(unavailable)?;
        sqlx::query("SELECT i.id FROM billium_invoice i WHERE EXISTS (
            SELECT FROM billium_invoice_line l JOIN billium_allocation a ON a.obligation_id=l.obligation_id
            WHERE l.invoice_id=i.id AND a.payment_id=$1) ORDER BY i.id FOR UPDATE").bind(&payment).fetch_all(tx.conn()).await.map_err(unavailable)?;
        sqlx::query("SELECT i.id FROM billium_settlement_intent i JOIN billium_observed_payment p ON p.business_intent_ref=i.business_intent_ref
            WHERE p.id=$1 FOR UPDATE OF i").bind(&payment).fetch_one(tx.conn()).await.map_err(unavailable)?;
        sqlx::query("SELECT id FROM billium_observed_payment WHERE id=$1 FOR UPDATE")
            .bind(&payment)
            .fetch_one(tx.conn())
            .await
            .map_err(unavailable)?;
        let (allocated,captured,refunded,account,currency):(i64,i64,i64,String,String)=sqlx::query_as(
            "SELECT p.allocated_minor,r.captured_minor,r.refunded_minor,i.billing_account_ref,p.currency
            FROM billium_observed_payment p JOIN billium_payment_revision r ON r.payment_id=p.id AND r.revision=p.applied_revision
            JOIN billium_settlement_intent i ON i.business_intent_ref=p.business_intent_ref WHERE p.id=$1")
            .bind(&payment).fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
        let excess = allocated - (captured - refunded);
        if refunded != self.refunded_minor || excess <= 0 {
            return Err(ProblemCode::ValidationInvalid);
        }
        let reversals = Release {
            cmd,
            reference,
            at,
            parts: 0,
        }
        .apply(tx, ReleaseScope::Payment(&payment), excess, "refund")
        .await?;
        let mut notes = Vec::new();
        if self.mode == ReallocationMode::CreditNote {
            // Derive credits only from the journal actually posted by this root.
            sqlx::query("UPDATE billium_obligation o SET credited_minor=o.credited_minor+s.amount,revision=o.revision+1
                FROM (SELECT obligation_id,sum(reversed_minor-placed_minor)::bigint AS amount FROM billium_allocation
                WHERE receipt_id=$1 GROUP BY obligation_id) s WHERE o.id=s.obligation_id")
                .bind(cmd.id().as_str()).execute(tx.conn()).await.map_err(write_error)?;
            let rows: Vec<(String,String,i64)>=sqlx::query_as("SELECT a.entry_ref,o.obligation_ref,a.reversed_minor-a.placed_minor
                FROM billium_allocation a JOIN billium_obligation o ON o.id=a.obligation_id WHERE a.receipt_id=$1 ORDER BY a.part")
                .bind(cmd.id().as_str()).fetch_all(tx.conn()).await.map_err(unavailable)?;
            for (entry, obligation, amount) in rows {
                notes.push(json!({"credit_note_ref":entry,"obligation_ref":obligation,"amount_minor":amount.to_string()}));
            }
            sqlx::query("UPDATE billium_invoice i SET credited_minor=i.credited_minor+s.amount,revision=i.revision+1,
                status=billium_collection_status(i.total_minor,i.credited_minor+i.allocated_minor+s.amount)
                FROM (SELECT l.invoice_id,sum(a.reversed_minor-a.placed_minor)::bigint AS amount FROM billium_allocation a
                JOIN billium_invoice_line l ON l.obligation_id=a.obligation_id WHERE a.receipt_id=$1 GROUP BY l.invoice_id) s WHERE i.id=s.invoice_id")
                .bind(cmd.id().as_str()).execute(tx.conn()).await.map_err(write_error)?;
        }
        let body = json!({"receipt_ref":reference,"payment_id":payment,"payment_ref":self.payment_ref,"source_authority":self.source_authority,
            "billing_account_ref":account,"currency":currency,"mode":self.mode,"cause":"refund","policy_version":self.policy_version,
            "excess_minor":excess.to_string(),"reversals":reversals,"credit_notes":notes});
        let mut events = vec![event(cmd, "allocation.applied.v1", at, body.clone())?];
        if !notes.is_empty() {
            let mut note = event(cmd, "credit_note.issued.v1", at, body.clone())?;
            note.id = part_id(cmd, "evt", 1, at)?;
            events.push(note);
        }
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(&body)?,
            events,
        })
    }
}
