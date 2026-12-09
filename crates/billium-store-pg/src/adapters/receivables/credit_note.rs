use std::collections::BTreeMap;

use billium_core::{Money, ProblemCode, UtcTimestamp};
use billium_ledger::{CreditNoteMode, IssueCreditNote, adjusted_balance};
use billium_platform::{AppliedCommand, FinancialCommand, JsonObject};
use serde_json::json;

use super::{
    Mutation,
    corrections::{LockedInvoice, Original},
    event,
    reallocations::{Release, ReleaseScope},
    unavailable, write_error,
};
use crate::TenantTx;

impl Mutation for IssueCreditNote {
    const KIND: &'static str = "ledger.credit_note";

    fn business_ref(&self) -> Result<String, ProblemCode> {
        self.validate()?;
        Ok(format!("credit-note:{}", self.credit_note_ref))
    }

    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let refs: Vec<_> = self
            .lines
            .iter()
            .map(|l| l.obligation_ref.as_str())
            .collect();
        // Follow the same obligation-then-invoice lock order as issuance.
        let rows: Vec<(String,String,i64)> = sqlx::query_as(
            "SELECT o.obligation_ref,o.id,o.open_minor FROM billium_obligation o
             JOIN billium_invoice_line l ON l.obligation_id=o.id JOIN billium_invoice i ON i.id=l.invoice_id
             WHERE o.billing_account_ref=$1 AND i.invoice_ref=$2 AND o.obligation_ref=ANY($3)
             ORDER BY o.id FOR UPDATE OF o")
            .bind(&self.billing_account_ref).bind(&self.invoice_ref).bind(&refs)
            .fetch_all(tx.conn()).await.map_err(unavailable)?;
        if rows.len() != refs.len() {
            return Err(ProblemCode::ReferenceUnknown);
        }
        let invoice = LockedInvoice::load(tx, &self.billing_account_ref, &self.invoice_ref).await?;
        let source = Original::issued(&self.billing_account_ref, &invoice)?;
        let currency = invoice.total.currency;
        let balances: BTreeMap<_, _> = rows
            .into_iter()
            .map(|(r, id, open)| (r, (id, open)))
            .collect();
        let mut ids = Vec::new();
        let mut amounts = Vec::new();
        let mut lines = Vec::new();
        let mut credited = invoice.credited;
        let mut release = Release {
            cmd,
            reference,
            at,
            parts: 0,
        };
        for (index, line) in self.lines.iter().enumerate() {
            let (id, open) = balances
                .get(&line.obligation_ref)
                .ok_or(ProblemCode::ReferenceUnknown)?;
            let needed = (line.money.minor - *open).max(0);
            let released = if needed > 0 && matches!(self.mode, CreditNoteMode::ReverseAllocations)
            {
                release
                    .apply(tx, ReleaseScope::Obligation(id), needed, "credit_note")
                    .await?
            } else {
                vec![]
            };
            let released_minor = if released.is_empty() { 0 } else { needed };
            adjusted_balance(
                Money::new(*open + released_minor, currency),
                Money::new(-line.money.minor, line.money.currency),
            )?;
            credited = credited
                .checked_add(line.money.minor)
                .ok_or(ProblemCode::ValidationInvalid)?;
            ids.push(id.as_str());
            amounts.push(line.money.minor);
            let line_ref = if self.lines.len() == 1 {
                self.credit_note_ref.clone()
            } else {
                format!("{}#{}", self.credit_note_ref, index + 1)
            };
            lines.push(
                json!({"credit_note_ref":line_ref,"obligation_ref":line.obligation_ref,
                "amount_minor":line.money.minor.to_string(),"released_minor":released_minor.to_string(),"released":released}),
            );
        }
        if credited > invoice.total.minor {
            return Err(ProblemCode::AllocationExceedsOpen);
        }
        let count = i32::try_from(lines.len()).map_err(|_| ProblemCode::ValidationInvalid)?;
        sqlx::query("UPDATE billium_obligation o SET credited_minor=credited_minor+l.amount,revision=revision+1
            FROM unnest($1::text[],$2::bigint[]) AS l(id,amount) WHERE o.id=l.id")
            .bind(&ids).bind(&amounts).execute(tx.conn()).await.map_err(write_error)?;
        let (revision,status): (i32,String) = sqlx::query_as(
            "UPDATE billium_invoice SET credited_minor=$2,status=billium_collection_status(total_minor,allocated_minor+$2),revision=revision+$3
            WHERE id=$1 RETURNING revision,status",
        )
        .bind(&invoice.id)
        .bind(credited)
        .bind(count)
        .fetch_one(tx.conn())
        .await
        .map_err(write_error)?;
        let body = json!({"receipt_ref":reference,"credit_note_ref":self.credit_note_ref,"invoice_ref":self.invoice_ref,
            "mode":self.mode,"reason":self.reason,"legal_document_ref":self.legal_document_ref,"currency":currency,"lines":lines});
        let mut payload = body.clone();
        payload["billing_account_ref"] = json!(self.billing_account_ref);
        payload["invoice_status"] = json!(status);
        payload["revision"] = json!(revision);
        let publication = event(cmd, "credit_note.issued.v1", at, payload)?;
        source.record(tx, cmd, &publication).await?;
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(&body)?,
            events: vec![publication],
        })
    }
}
