use billium_core::{Money, ProblemCode, UtcTimestamp};
use billium_ledger::{
    AdjustObligation, MarkUncollectible, RecordCustomerCredit, RecordWriteOff, adjusted_balance,
};
use billium_platform::{
    AppliedCommand, FinancialCommand, JsonObject, OutboxEvent, valid_reference,
};
use serde_json::json;
use sqlx::Row;

use super::{Mutation, event, invoice::money, related_id, unavailable, write_error};
use crate::TenantTx;

pub(super) fn identity(
    prefix: &str,
    reference: &str,
    other: &[&str],
) -> Result<String, ProblemCode> {
    if !valid_reference(reference) || !other.iter().all(|s| valid_reference(s)) {
        return Err(ProblemCode::ValidationInvalid);
    }
    Ok(format!("{prefix}:{reference}"))
}

pub(super) struct LockedInvoice {
    pub(super) id: String,
    status: String,
    pub(super) total: Money,
    pub(super) credited: i64,
    issue_receipt: Option<String>,
}

impl LockedInvoice {
    pub(super) async fn load(
        tx: &mut TenantTx,
        account: &str,
        reference: &str,
    ) -> Result<Self, ProblemCode> {
        let row = sqlx::query(
            "SELECT id,status,total_minor,credited_minor,currency FROM billium_invoice
            WHERE billing_account_ref=$1 AND invoice_ref=$2 FOR UPDATE",
        )
        .bind(account)
        .bind(reference)
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .ok_or(ProblemCode::ReferenceUnknown)?;
        // Read after the lock so an issue that just committed has visible evidence.
        let issue_receipt = sqlx::query_scalar("SELECT src.receipt_id FROM billium_ledger_origin b
            JOIN billium_invoice_issue_source src ON src.receipt_id=b.id WHERE b.receipt_ref='invoice-issue:'||$1")
            .bind(reference).fetch_optional(tx.conn()).await.map_err(unavailable)?;
        Ok(Self {
            id: row.try_get("id").map_err(unavailable)?,
            status: row.try_get("status").map_err(unavailable)?,
            total: money(
                row.try_get("total_minor").map_err(unavailable)?,
                row.try_get("currency").map_err(unavailable)?,
            )?,
            credited: row.try_get("credited_minor").map_err(unavailable)?,
            issue_receipt,
        })
    }

    fn issued(&self) -> Result<&str, ProblemCode> {
        if self.status == "draft" {
            return Err(ProblemCode::InvoiceTransitionInvalid);
        }
        self.issue_receipt
            .as_deref()
            .ok_or(ProblemCode::LookupUnavailable)
    }
}

/// Scoped foreign keys and frozen issue source for an immutable journal entry.
pub(super) struct Original<'a> {
    account: &'a str,
    currency: &'a str,
    obligation: Option<&'a str>,
    invoice: Option<&'a str>,
    issue_receipt: Option<&'a str>,
}

impl<'a> Original<'a> {
    pub(super) fn issued(
        account: &'a str,
        invoice: &'a LockedInvoice,
    ) -> Result<Self, ProblemCode> {
        Ok(Self {
            account,
            currency: invoice.total.currency.as_str(),
            invoice: Some(&invoice.id),
            obligation: None,
            issue_receipt: Some(invoice.issued()?),
        })
    }

    pub(super) async fn record(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        publication: &OutboxEvent,
    ) -> Result<(), ProblemCode> {
        sqlx::query("INSERT INTO billium_receivable_correction
            (receipt_id,billing_account_ref,currency,obligation_id,invoice_id,issue_receipt_id,kind,occurred_at,evidence)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8::text::timestamptz,$9)")
            .bind(cmd.id().as_str()).bind(self.account).bind(self.currency).bind(self.obligation)
            .bind(self.invoice).bind(self.issue_receipt).bind(&publication.topic)
            .bind(publication.occurred_at.to_string()).bind(publication.payload.canonical()?)
            .execute(tx.conn()).await.map_err(write_error)?;
        Ok(())
    }
}

impl Mutation for AdjustObligation {
    const KIND: &'static str = "ledger.adjustment";

    fn business_ref(&self) -> Result<String, ProblemCode> {
        identity(
            "adjustment",
            &self.adjustment_ref,
            &[
                &self.billing_account_ref,
                &self.obligation_ref,
                &self.cause_ref,
            ],
        )
    }

    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let (id, currency, open, basis): (String,String,i64,String) = sqlx::query_as(
            "SELECT id,currency,open_minor,basis_ref FROM billium_obligation WHERE billing_account_ref=$1 AND obligation_ref=$2 FOR UPDATE")
            .bind(&self.billing_account_ref).bind(&self.obligation_ref).fetch_optional(tx.conn()).await.map_err(unavailable)?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        if self.money.currency.as_str() != currency {
            return Err(ProblemCode::MoneyCurrencyMismatch);
        }
        // Probe membership after acquiring the obligation lock, as in issue_invoice.
        let invoice: Option<(String,String,i64,i64)> = sqlx::query_as("SELECT i.id,i.status,i.total_minor,i.tax_minor
            FROM billium_invoice_line l JOIN billium_invoice i ON i.id=l.invoice_id WHERE l.obligation_id=$1 FOR UPDATE OF i")
            .bind(&id).fetch_optional(tx.conn()).await.map_err(unavailable)?;
        if invoice
            .as_ref()
            .is_some_and(|(_, status, _, _)| status != "draft")
        {
            return Err(ProblemCode::InvoiceFrozen);
        }
        adjusted_balance(money(open, &currency)?, self.money)?;
        if let Some((invoice_id, _, total, tax)) = &invoice {
            let new_total = adjusted_balance(money(*total, &currency)?, self.money)?;
            if new_total.minor < *tax {
                return Err(ProblemCode::ValidationInvalid);
            }
            sqlx::query(
                "UPDATE billium_invoice SET total_minor=$2,revision=revision+1 WHERE id=$1",
            )
            .bind(invoice_id)
            .bind(new_total.minor)
            .execute(tx.conn())
            .await
            .map_err(write_error)?;
        }
        let revision: i32 = sqlx::query_scalar(
            "UPDATE billium_obligation SET adjusted_minor=adjusted_minor+$2,revision=revision+1
            WHERE id=$1 RETURNING revision",
        )
        .bind(&id)
        .bind(self.money.minor)
        .fetch_one(tx.conn())
        .await
        .map_err(write_error)?;
        let publication = event(
            cmd,
            "obligation.adjusted.v1",
            at,
            json!({
                "adjustment_ref":self.adjustment_ref,"obligation_ref":self.obligation_ref,"basis_ref":basis,
                "billing_account_ref":self.billing_account_ref,"amount_minor":self.money.minor.to_string(),
                "currency":currency,"cause_ref":self.cause_ref,"revision":revision
            }),
        )?;
        Original {
            account: &self.billing_account_ref,
            currency: &currency,
            obligation: Some(&id),
            invoice: invoice.as_ref().map(|i| i.0.as_str()),
            issue_receipt: None,
        }
        .record(tx, cmd, &publication)
        .await?;
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(&json!({
                "receipt_ref":reference,"obligation_ref":self.obligation_ref,"adjustment_ref":self.adjustment_ref,"revision":revision
            }))?,
            events: vec![publication],
        })
    }
}

impl Mutation for RecordCustomerCredit {
    const KIND: &'static str = "ledger.customer_credit";
    fn business_ref(&self) -> Result<String, ProblemCode> {
        if self.money.minor <= 0 {
            return Err(ProblemCode::ValidationInvalid);
        }
        identity(
            "credit",
            &self.source_ref,
            &[&self.billing_account_ref, &self.credit_ref],
        )
    }
    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        _: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        sqlx::query("INSERT INTO billium_customer_credit
            (id,billing_account_ref,credit_ref,source_ref,currency,amount_minor,remaining_minor,receipt_id)
            VALUES ($1,$2,$3,$4,$5,$6,$6,$7)")
            .bind(related_id(cmd,"crd")?.as_str()).bind(&self.billing_account_ref).bind(&self.credit_ref)
            .bind(&self.source_ref).bind(self.money.currency.as_str()).bind(self.money.minor)
            .bind(cmd.id().as_str()).execute(tx.conn()).await.map_err(write_error)?;
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(&json!({
                "receipt_ref":reference,"credit_ref":self.credit_ref,"revision":1
            }))?,
            events: vec![],
        })
    }
}

impl Mutation for RecordWriteOff {
    const KIND: &'static str = "ledger.write_off";
    fn business_ref(&self) -> Result<String, ProblemCode> {
        if self.money.minor <= 0 {
            return Err(ProblemCode::ValidationInvalid);
        }
        identity(
            "doc-writeoff",
            &self.correction_ref,
            &[&self.billing_account_ref, &self.invoice_ref, &self.reason],
        )
    }
    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let invoice = LockedInvoice::load(tx, &self.billing_account_ref, &self.invoice_ref).await?;
        let source = Original::issued(&self.billing_account_ref, &invoice)?;
        if self.money.currency != invoice.total.currency {
            return Err(ProblemCode::MoneyCurrencyMismatch);
        }
        if self.money.minor > invoice.total.minor {
            return Err(ProblemCode::ValidationInvalid);
        }
        let publication = event(
            cmd,
            "write_off.recorded.v1",
            at,
            json!({
                "receipt_ref":reference,"correction_ref":self.correction_ref,"invoice_ref":self.invoice_ref,
                "billing_account_ref":self.billing_account_ref,"amount_minor":self.money.minor.to_string(),
                "currency":self.money.currency,"reason":self.reason
            }),
        )?;
        source.record(tx, cmd, &publication).await?;
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: publication.payload.clone(),
            events: vec![publication],
        })
    }
}

impl Mutation for MarkUncollectible {
    const KIND: &'static str = "ledger.invoice_uncollectible";
    fn business_ref(&self) -> Result<String, ProblemCode> {
        identity(
            "invoice-uncollectible",
            &self.invoice_ref,
            &[
                &self.billing_account_ref,
                &self.reason_ref,
                &self.authorization_ref,
            ],
        )
    }
    async fn write(
        &self,
        tx: &mut TenantTx,
        _: &FinancialCommand,
        reference: &str,
        _: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let invoice = LockedInvoice::load(tx, &self.billing_account_ref, &self.invoice_ref).await?;
        if !matches!(invoice.status.as_str(), "issued" | "partially_paid") {
            return Err(ProblemCode::InvoiceTransitionInvalid);
        }
        let revision: i32 = sqlx::query_scalar(
            "UPDATE billium_invoice SET status='uncollectible',revision=revision+1
            WHERE id=$1 RETURNING revision",
        )
        .bind(&invoice.id)
        .fetch_one(tx.conn())
        .await
        .map_err(write_error)?;
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(&json!({
                "receipt_ref": reference,
                "invoice_ref": self.invoice_ref,
                "status": "uncollectible",
                "revision": revision,
                "reason_ref": self.reason_ref,
                "authorization_ref": self.authorization_ref
            }))?,
            events: vec![],
        })
    }
}
