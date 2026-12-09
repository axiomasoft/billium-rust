use std::collections::BTreeMap;

use billium_core::{Money, ProblemCode, UtcTimestamp};
use billium_ledger::{CreateInvoice, InvoiceTotals, IssueInvoice};
use billium_platform::{AppliedCommand, FinancialCommand, JsonObject, valid_reference};
use serde_json::json;

use super::{Mutation, event, related_id, unavailable, write_error};
use crate::TenantTx;

fn snapshot(value: Option<&JsonObject>) -> Result<String, ProblemCode> {
    value.map_or_else(|| Ok("{}".to_owned()), JsonObject::canonical)
}

pub(in crate::adapters) fn money(minor: i64, currency: &str) -> Result<Money, ProblemCode> {
    Ok(Money::new(
        minor,
        currency
            .parse()
            .map_err(|_| ProblemCode::LookupUnavailable)?,
    ))
}

impl Mutation for CreateInvoice {
    const KIND: &'static str = "ledger.invoice_create";
    fn business_ref(&self) -> Result<String, ProblemCode> {
        self.validate()?;
        Ok(format!("invoice-create:{}", self.invoice_ref))
    }
    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        _: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let refs: Vec<_> = self
            .lines
            .iter()
            .map(|l| l.obligation_ref.as_str())
            .collect();
        let locked: Vec<(String,String,String,String,i64,i64)> = sqlx::query_as(
            "SELECT obligation_ref,id,customer_ref,currency,amount_due_minor+adjusted_minor,allocated_minor FROM billium_obligation
             WHERE billing_account_ref=$1 AND obligation_ref=ANY($2) ORDER BY id FOR UPDATE")
            .bind(&self.billing_account_ref).bind(&refs).fetch_all(tx.conn()).await.map_err(unavailable)?;
        if locked.len() != refs.len() {
            return Err(ProblemCode::ReferenceUnknown);
        }
        let mut debts = BTreeMap::new();
        let mut allocated = 0_i64;
        for (reference, id, customer, currency, minor, placed) in locked {
            if customer != self.customer_ref {
                return Err(ProblemCode::ValidationInvalid);
            }
            allocated = allocated
                .checked_add(placed)
                .ok_or(ProblemCode::ValidationInvalid)?;
            debts.insert(reference, (id, money(minor, &currency)?));
        }
        let mut ids = Vec::with_capacity(refs.len());
        let mut amounts = Vec::with_capacity(refs.len());
        let mut taxes = Vec::with_capacity(refs.len());
        let mut snapshots = Vec::with_capacity(refs.len());
        let mut lines = Vec::with_capacity(refs.len());
        for line in &self.lines {
            let (id, amount) = debts
                .remove(&line.obligation_ref)
                .ok_or(ProblemCode::ReferenceUnknown)?;
            ids.push(id);
            amounts.push(amount.minor);
            taxes.push(line.tax_minor);
            snapshots.push(snapshot(line.snapshot.as_ref())?);
            lines.push((amount, line.tax_minor));
        }
        let totals = InvoiceTotals::from_lines(lines)?;
        // A separate READ COMMITTED statement sees any attachment made by a writer
        // that held an obligation lock when the ordered SELECT started.
        let attached: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM billium_invoice_line WHERE obligation_id=ANY($1))",
        )
        .bind(&ids)
        .fetch_one(tx.conn())
        .await
        .map_err(unavailable)?;
        if attached {
            return Err(ProblemCode::InvoiceFrozen);
        }
        let invoice_id = related_id(cmd, "inv")?;
        let currency = totals.total().currency.as_str();
        sqlx::query("INSERT INTO billium_invoice (id,billing_account_ref,invoice_ref,customer_ref,currency,total_minor,tax_minor,snapshot,allocated_minor)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
            .bind(invoice_id.as_str()).bind(&self.billing_account_ref).bind(&self.invoice_ref).bind(&self.customer_ref)
            .bind(currency).bind(totals.total().minor).bind(totals.tax().minor).bind(snapshot(self.snapshot.as_ref())?).bind(allocated)
            .execute(tx.conn()).await.map_err(write_error)?;
        sqlx::query("INSERT INTO billium_invoice_line (billing_account_ref,currency,invoice_id,obligation_id,position,amount_minor,tax_minor,snapshot)
            SELECT $1,$2,$3,id,pos-1,amount,tax,snapshot FROM unnest($4::text[],$5::bigint[],$6::bigint[],$7::text[])
            WITH ORDINALITY AS lines(id,amount,tax,snapshot,pos)")
            .bind(&self.billing_account_ref).bind(currency).bind(invoice_id.as_str()).bind(&ids)
            .bind(&amounts).bind(&taxes).bind(&snapshots).execute(tx.conn()).await.map_err(write_error)?;
        sqlx::query("UPDATE billium_obligation SET revision=revision+1 WHERE id=ANY($1)")
            .bind(&ids)
            .execute(tx.conn())
            .await
            .map_err(unavailable)?;
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(
                &json!({"receipt_ref":reference,"invoice_ref":self.invoice_ref,
                "status":"draft","revision":1,"total_minor":totals.total().minor.to_string()}),
            )?,
            events: vec![],
        })
    }
}

impl Mutation for IssueInvoice {
    const KIND: &'static str = "ledger.invoice_issue";
    fn business_ref(&self) -> Result<String, ProblemCode> {
        if !valid_reference(&self.billing_account_ref)
            || !valid_reference(&self.invoice_ref)
            || self.expected_revision.is_some_and(|v| v < 1)
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(format!("invoice-issue:{}", self.invoice_ref))
    }
    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let locked: Vec<(i64,String,i64)> = sqlx::query_as(
            "SELECT o.amount_due_minor+o.adjusted_minor,o.currency,l.tax_minor FROM billium_invoice i
             JOIN billium_invoice_line l ON l.invoice_id=i.id JOIN billium_obligation o ON o.id=l.obligation_id
             WHERE i.billing_account_ref=$1 AND i.invoice_ref=$2 ORDER BY o.id FOR UPDATE OF o")
            .bind(&self.billing_account_ref).bind(&self.invoice_ref).fetch_all(tx.conn()).await.map_err(unavailable)?;
        let (id,status,revision): (String,String,i32) = sqlx::query_as(
            "SELECT id,status,revision FROM billium_invoice WHERE billing_account_ref=$1 AND invoice_ref=$2 FOR UPDATE")
            .bind(&self.billing_account_ref).bind(&self.invoice_ref).fetch_optional(tx.conn()).await.map_err(unavailable)?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        if status != "draft" {
            return Err(ProblemCode::InvoiceTransitionInvalid);
        }
        if self.expected_revision.is_some_and(|v| v != revision) {
            return Err(ProblemCode::InvoiceFrozen);
        }
        let lines = locked
            .into_iter()
            .map(|(minor, currency, tax)| Ok((money(minor, &currency)?, tax)))
            .collect::<Result<Vec<_>, ProblemCode>>()?;
        let totals = InvoiceTotals::from_lines(lines)?;
        sqlx::query("UPDATE billium_invoice_line l SET amount_minor=o.amount_due_minor+o.adjusted_minor
            FROM billium_obligation o WHERE l.invoice_id=$1 AND l.obligation_id=o.id AND l.amount_minor<>o.amount_due_minor+o.adjusted_minor")
            .bind(&id).execute(tx.conn()).await.map_err(write_error)?;
        let (revision,issued_status): (i32,String) = sqlx::query_as("UPDATE billium_invoice SET status=CASE WHEN allocated_minor=0 THEN 'issued' ELSE billium_collection_status($2,allocated_minor) END,revision=revision+1,
            total_minor=$2,tax_minor=$3,issued_at=$4::text::timestamptz WHERE id=$1 RETURNING revision,status")
            .bind(&id).bind(totals.total().minor).bind(totals.tax().minor).bind(at.to_string())
            .fetch_one(tx.conn()).await.map_err(write_error)?;
        let total = totals.total().minor.to_string();
        let currency = totals.total().currency;
        let payload = json!({"invoice_ref":self.invoice_ref,"billing_account_ref":self.billing_account_ref,
            "revision":revision,"total_minor":total,"currency":currency,"legal_document_ref":null});
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(
                &json!({"receipt_ref":reference,"invoice_ref":self.invoice_ref,
                "billing_account_ref":self.billing_account_ref,"status":issued_status,"revision":revision,
                "total_minor":total,"currency":currency,"legal_document_ref":null}),
            )?,
            events: vec![event(cmd, "invoice.issued.v1", at, payload)?],
        })
    }
}
