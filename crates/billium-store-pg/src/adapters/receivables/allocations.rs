use super::{Mutation, corrections::identity, event, part_id, unavailable, write_error};
use crate::TenantTx;
use billium_core::{ProblemCode, UtcTimestamp};
use billium_ledger::{Allocate, AllocationSource, ReverseAllocation};
use billium_platform::{AppliedCommand, FinancialCommand, JsonObject};
use serde_json::{Value, json};
use sqlx::{Row, postgres::PgRow};

fn posting_error(err: sqlx::Error) -> ProblemCode {
    if let Some(db) = err.as_database_error()
        && db.code().as_deref() == Some("P0001")
        && let Ok(problem) = serde_json::from_value(json!(db.message()))
    {
        return problem;
    }
    write_error(err)
}

/// Both legs of an immutable posting. The DB checks source, target and capacity under row locks.
pub(super) struct Posting {
    account: String,
    obligation: String,
    obligation_ref: String,
    currency: String,
    payment: Option<String>,
    credit: Option<String>,
    placed: i64,
    reversed: i64,
    original_id: Option<String>,
    original_ref: Option<String>,
}

impl Posting {
    pub(super) fn reverse(row: &PgRow, remainder: i64) -> Result<Self, ProblemCode> {
        let reversed = row.try_get("placed_minor").map_err(unavailable)?;
        if remainder < 0 || remainder >= reversed {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(Self {
            account: row.try_get("billing_account_ref").map_err(unavailable)?,
            obligation: row.try_get("obligation_id").map_err(unavailable)?,
            obligation_ref: row.try_get("obligation_ref").map_err(unavailable)?,
            currency: row.try_get("currency").map_err(unavailable)?,
            payment: row.try_get("payment_id").map_err(unavailable)?,
            credit: row.try_get("credit_id").map_err(unavailable)?,
            original_id: Some(row.try_get("id").map_err(unavailable)?),
            original_ref: Some(row.try_get("entry_ref").map_err(unavailable)?),
            placed: remainder,
            reversed,
        })
    }

    pub(super) async fn record(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        entry: &str,
        part: i32,
        cause: &str,
        at: UtcTimestamp,
    ) -> Result<Value, ProblemCode> {
        let id = part_id(cmd, "alc", part, at)?;
        sqlx::query("INSERT INTO billium_allocation (id,part,entry_ref,receipt_id,billing_account_ref,currency,obligation_id,payment_id,
            credit_id,placed_minor,reversed_minor,reverses_id,cause,occurred_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14::text::timestamptz)")
            .bind(id.as_str()).bind(part).bind(entry).bind(cmd.id().as_str()).bind(&self.account).bind(&self.currency)
            .bind(&self.obligation).bind(&self.payment).bind(&self.credit).bind(self.placed).bind(self.reversed)
            .bind(&self.original_id).bind(cause).bind(at.to_string()).execute(tx.conn()).await.map_err(posting_error)?;
        let invoice: Option<(String,String)>=sqlx::query_as("SELECT i.invoice_ref,i.status FROM billium_invoice_line l JOIN billium_invoice i ON i.id=l.invoice_id WHERE l.obligation_id=$1")
            .bind(&self.obligation).fetch_optional(tx.conn()).await.map_err(unavailable)?;
        let (invoice_ref, invoice_status) = invoice.unzip();
        let mut body = json!({"receipt_ref":entry,"billing_account_ref":self.account,"obligation_ref":self.obligation_ref,
            "allocation_id":id.as_str(),"obligation_id":self.obligation,"payment_id":self.payment,"customer_credit_id":self.credit,
            "currency":self.currency,"cause":cause,"invoice_ref":invoice_ref,"invoice_status":invoice_status,
            "source_kind":if self.payment.is_some() {"payment"} else {"customer_credit"}});
        if let Some(original) = &self.original_ref {
            body["remainder_allocation_ref"] = json!((self.placed > 0).then_some(id.as_str()));
            body["reverses_id"] = json!(self.original_id);
            body["reverses_receipt_ref"] = json!(original);
            body["amount_minor"] = json!((-self.reversed).to_string());
            body["reversed_minor"] = json!(self.reversed.to_string());
            body["remainder_minor"] = json!(self.placed.to_string());
            body["reopened_minor"] = json!((self.reversed - self.placed).to_string());
        } else {
            body["amount_minor"] = json!(self.placed.to_string());
        }
        Ok(body)
    }
}

impl Mutation for Allocate {
    const KIND: &'static str = "ledger.allocation";
    fn business_ref(&self) -> Result<String, ProblemCode> {
        if self.money.minor <= 0 {
            return Err(ProblemCode::ValidationInvalid);
        }
        let mut refs = vec![
            self.billing_account_ref.as_str(),
            &self.obligation_ref,
            &self.cause,
        ];
        match &self.source {
            AllocationSource::Payment {
                source_authority,
                operation_ref,
            } => refs.extend([source_authority.as_str(), operation_ref.as_str()]),
            AllocationSource::CustomerCredit { credit_ref } => refs.push(credit_ref),
        }
        identity("allocation", &self.allocation_ref, &refs)
    }
    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let (debt,currency):(String,String)=sqlx::query_as("SELECT id,currency FROM billium_obligation WHERE billing_account_ref=$1 AND obligation_ref=$2")
            .bind(&self.billing_account_ref).bind(&self.obligation_ref).fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
        if self.money.currency.as_str() != currency {
            return Err(ProblemCode::MoneyCurrencyMismatch);
        }
        let (payment, credit, source_ref) = match &self.source {
            AllocationSource::Payment {
                source_authority,
                operation_ref,
            } => {
                let id:String= sqlx::query_scalar("SELECT id FROM billium_observed_payment WHERE source_authority=$1 AND operation_ref=$2 AND parent_id IS NULL")
                    .bind(source_authority).bind(operation_ref).fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
                (Some(id), None, operation_ref)
            }
            AllocationSource::CustomerCredit { credit_ref } => {
                let id:String= sqlx::query_scalar("SELECT id FROM billium_customer_credit WHERE billing_account_ref=$1 AND credit_ref=$2")
                    .bind(&self.billing_account_ref).bind(credit_ref).fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
                (None, Some(id), credit_ref)
            }
        };
        let posting = Posting {
            account: self.billing_account_ref.clone(),
            obligation: debt,
            obligation_ref: self.obligation_ref.clone(),
            currency,
            payment,
            credit,
            placed: self.money.minor,
            reversed: 0,
            original_ref: None,
            original_id: None,
        };
        let mut body = posting
            .record(tx, cmd, reference, 0, &self.cause, at)
            .await?;
        body["source_ref"] = json!(source_ref);
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(&body)?,
            events: vec![event(cmd, "allocation.applied.v1", at, body)?],
        })
    }
}

impl Mutation for ReverseAllocation {
    const KIND: &'static str = "ledger.allocation_reversal";
    fn business_ref(&self) -> Result<String, ProblemCode> {
        if self.original_entry_ref.is_empty()
            || self.original_entry_ref.len() > 240
            || self.original_entry_ref.contains('\0')
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        identity(
            "reversal",
            &self.reversal_ref,
            &[&self.billing_account_ref, &self.cause],
        )
    }
    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let row=sqlx::query("SELECT a.*,o.obligation_ref FROM billium_allocation a JOIN billium_obligation o ON o.id=a.obligation_id
            WHERE a.billing_account_ref=$1 AND (a.entry_ref=$2 OR a.id=$2)")
            .bind(&self.billing_account_ref).bind(&self.original_entry_ref).fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
        let currency: &str = row.try_get("currency").map_err(unavailable)?;
        if self
            .remainder
            .is_some_and(|m| m.currency.as_str() != currency)
        {
            return Err(ProblemCode::MoneyCurrencyMismatch);
        }
        let posting = Posting::reverse(&row, self.remainder.map_or(0, |m| m.minor))?;
        let body = posting
            .record(tx, cmd, reference, 0, &self.cause, at)
            .await?;
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(&body)?,
            events: vec![event(cmd, "allocation.applied.v1", at, body)?],
        })
    }
}
