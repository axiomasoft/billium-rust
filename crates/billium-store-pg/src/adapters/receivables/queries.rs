use billium_core::{ProblemCode, scan_json_strict};
use billium_ledger::{
    CorrectionEntry, DueCursor, DueObligations, DuePage, Invoice, InvoiceLine, Obligation,
    ReadInvoice, ReadInvoiceCorrections, ReadObligation,
};
use billium_platform::{JsonObject, valid_reference};
use billium_ports::{PortFuture, SemanticQuery};
use sqlx::{Row, postgres::PgRow};

use super::{invoice::money, unavailable};
use crate::{PgStore, TenantScope, adapters::query::problem};

fn obligation(row: PgRow) -> Result<Obligation, ProblemCode> {
    let policy: Option<&str> = row.try_get("due_policy").map_err(unavailable)?;
    let id: &str = row.try_get("id").map_err(unavailable)?;
    Ok(Obligation {
        id: id.parse().map_err(|_| ProblemCode::LookupUnavailable)?,
        obligation_ref: row.try_get("obligation_ref").map_err(unavailable)?,
        basis_ref: row.try_get("basis_ref").map_err(unavailable)?,
        customer_ref: row.try_get("customer_ref").map_err(unavailable)?,
        component_ref: row.try_get("component_ref").map_err(unavailable)?,
        terms_digest: row.try_get("terms_digest").map_err(unavailable)?,
        status: row.try_get("status").map_err(unavailable)?,
        open: money(
            row.try_get("open_minor").map_err(unavailable)?,
            row.try_get("currency").map_err(unavailable)?,
        )?,
        invoice_ref: row.try_get("invoice_ref").map_err(unavailable)?,
        revision: row.try_get("revision").map_err(unavailable)?,
        due_policy: policy
            .map(|s| JsonObject::parse(s.as_bytes())?.decode())
            .transpose()?,
    })
}

const DUE_FIRST_PAGE: &str = "SELECT * FROM billium_obligation_view WHERE billing_account_ref=$1
    AND open_minor>0 AND due_at <= $2::text::timestamptz
    AND (collection_eligible_at IS NULL OR collection_eligible_at <= $2::text::timestamptz)
    ORDER BY due_at,id LIMIT $3";

const DUE_AFTER_CURSOR: &str = "SELECT * FROM billium_obligation_view WHERE billing_account_ref=$1
    AND open_minor>0 AND due_at <= $2::text::timestamptz
    AND (collection_eligible_at IS NULL OR collection_eligible_at <= $2::text::timestamptz)
    AND (due_at,id) > ($3::text::timestamptz,$4) ORDER BY due_at,id LIMIT $5";

impl SemanticQuery<ReadObligation> for PgStore {
    type Context = TenantScope;
    type Output = Obligation;
    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        query: ReadObligation,
    ) -> PortFuture<'a, Obligation> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let row = sqlx::query("SELECT * FROM billium_obligation_view WHERE billing_account_ref=$1 AND obligation_ref=$2")
                .bind(query.account).bind(query.reference).fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
            let result = obligation(row)?;
            tx.commit().await.map_err(problem)?;
            Ok(result)
        })
    }
}

impl SemanticQuery<ReadInvoice> for PgStore {
    type Context = TenantScope;
    type Output = Invoice;
    fn execute<'a>(&'a self, ctx: &'a TenantScope, query: ReadInvoice) -> PortFuture<'a, Invoice> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let row = sqlx::query("SELECT id,status,revision,currency,total_minor,total_minor-credited_minor-allocated_minor AS open_minor,tax_minor,subtotal_minor,snapshot::text,
                to_char(issued_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS issued_at
                FROM billium_invoice WHERE billing_account_ref=$1 AND invoice_ref=$2")
                .bind(&query.account).bind(&query.reference).fetch_optional(tx.conn()).await.map_err(unavailable)?
                .ok_or(ProblemCode::ReferenceUnknown)?;
            let id: &str = row.try_get("id").map_err(unavailable)?;
            let currency: &str = row.try_get("currency").map_err(unavailable)?;
            let snapshot: &str = row.try_get("snapshot").map_err(unavailable)?;
            let at: Option<&str> = row.try_get("issued_at").map_err(unavailable)?;
            let entries: Vec<(String, i64, i64, String)> = sqlx::query_as(
                "SELECT o.obligation_ref,l.amount_minor,l.tax_minor,l.snapshot::text FROM billium_invoice_line l
                 JOIN billium_obligation o ON o.id=l.obligation_id WHERE l.invoice_id=$1 AND l.billing_account_ref=$2 ORDER BY l.position")
                .bind(id).bind(query.account).fetch_all(tx.conn()).await.map_err(unavailable)?;
            let lines = entries
                .into_iter()
                .map(|(obligation_ref, amount, tax, snapshot)| {
                    Ok(InvoiceLine {
                        obligation_ref,
                        amount: money(amount, currency)?,
                        tax: money(tax, currency)?,
                        snapshot: JsonObject::parse(snapshot.as_bytes())?,
                    })
                })
                .collect::<Result<_, ProblemCode>>()?;
            let result = Invoice {
                invoice_ref: query.reference,
                status: row.try_get("status").map_err(unavailable)?,
                revision: row.try_get("revision").map_err(unavailable)?,
                issued_at: at
                    .map(str::parse)
                    .transpose()
                    .map_err(|_| ProblemCode::LookupUnavailable)?,
                total: money(row.try_get("total_minor").map_err(unavailable)?, currency)?,
                open: money(row.try_get("open_minor").map_err(unavailable)?, currency)?,
                tax: money(row.try_get("tax_minor").map_err(unavailable)?, currency)?,
                subtotal: money(
                    row.try_get("subtotal_minor").map_err(unavailable)?,
                    currency,
                )?,
                snapshot: JsonObject::parse(snapshot.as_bytes())?,
                lines,
            };
            tx.commit().await.map_err(problem)?;
            Ok(result)
        })
    }
}

impl SemanticQuery<DueObligations> for PgStore {
    type Context = TenantScope;
    type Output = DuePage;
    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        query: DueObligations,
    ) -> PortFuture<'a, DuePage> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            if !valid_reference(&query.account) || !(1..=1000).contains(&query.limit) {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let as_of = query.as_of.to_string();
            let selection = [
                &ctx.tenant.to_string(),
                &ctx.installation,
                &ctx.seller,
                &ctx.environment,
                &query.account,
                &as_of,
            ];
            let bytes =
                serde_json::to_vec(&selection).map_err(|_| ProblemCode::ValidationInvalid)?;
            let binding = scan_json_strict(&bytes)
                .and_then(|v| v.envelope_digest("digest"))
                .map_err(|_| ProblemCode::ValidationInvalid)?;
            let after = query.after.as_ref();
            if after.is_some_and(|c| c.binding != binding || c.id.prefix() != "obl") {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT FROM billium_obligation WHERE billing_account_ref=$1)",
            )
            .bind(&query.account)
            .fetch_one(tx.conn())
            .await
            .map_err(unavailable)?;
            if !exists {
                return Err(ProblemCode::ReferenceUnknown.into());
            }
            // Two static statements instead of one `$3 IS NULL OR (due_at,id) > ...` filter:
            // a catch-all predicate is evaluated as a row filter, so every later page
            // re-walked the account's index from its first entry. The static keyset
            // comparison is an index condition on billium_obligation_due.
            let rows = match after {
                None => sqlx::query(DUE_FIRST_PAGE)
                    .bind(&query.account)
                    .bind(&as_of)
                    .bind(i64::from(query.limit) + 1)
                    .fetch_all(tx.conn())
                    .await
                    .map_err(unavailable)?,
                Some(cursor) => sqlx::query(DUE_AFTER_CURSOR)
                    .bind(&query.account)
                    .bind(&as_of)
                    .bind(cursor.due_at.to_string())
                    .bind(cursor.id.as_str())
                    .bind(i64::from(query.limit) + 1)
                    .fetch_all(tx.conn())
                    .await
                    .map_err(unavailable)?,
            };
            let limit = usize::from(query.limit);
            let more = rows.len() > limit;
            let obligations = rows
                .into_iter()
                .take(limit)
                .map(obligation)
                .collect::<Result<Vec<_>, _>>()?;
            let next = if more {
                let last = obligations.last().ok_or(ProblemCode::LookupUnavailable)?;
                let due_at = last
                    .due_policy
                    .as_ref()
                    .and_then(|p| p.due_at)
                    .ok_or(ProblemCode::LookupUnavailable)?;
                Some(DueCursor {
                    binding,
                    due_at,
                    id: last.id.clone(),
                })
            } else {
                None
            };
            tx.commit().await.map_err(problem)?;
            Ok(DuePage { obligations, next })
        })
    }
}

impl SemanticQuery<ReadInvoiceCorrections> for PgStore {
    type Context = TenantScope;
    type Output = Vec<CorrectionEntry>;

    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        query: ReadInvoiceCorrections,
    ) -> PortFuture<'a, Vec<CorrectionEntry>> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let id: String = sqlx::query_scalar(
                "SELECT id FROM billium_invoice WHERE billing_account_ref=$1 AND invoice_ref=$2",
            )
            .bind(&query.account)
            .bind(&query.invoice_ref)
            .fetch_optional(tx.conn())
            .await
            .map_err(unavailable)?
            .ok_or(ProblemCode::ReferenceUnknown)?;
            // Each OR arm is driven by its own index (invoice_id, obligation_id); a plain
            // `invoice_id=$2 OR obligation_id IN (...)` fell back to a sequential scan.
            let rows = sqlx::query("SELECT receipt_id,issue_receipt_id,kind,evidence,
                to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS at
                FROM billium_receivable_correction c WHERE billing_account_ref=$1 AND receipt_id IN (
                    SELECT receipt_id FROM billium_receivable_correction WHERE invoice_id=$2
                    UNION ALL
                    SELECT c2.receipt_id FROM billium_invoice_line l
                      JOIN billium_receivable_correction c2 ON c2.obligation_id=l.obligation_id WHERE l.invoice_id=$2)
                ORDER BY occurred_at,receipt_id")
                .bind(query.account).bind(id).fetch_all(tx.conn()).await.map_err(unavailable)?;
            let entries = rows
                .into_iter()
                .map(|row| {
                    let receipt: &str = row.try_get("receipt_id").map_err(unavailable)?;
                    let issue: Option<&str> =
                        row.try_get("issue_receipt_id").map_err(unavailable)?;
                    let at: &str = row.try_get("at").map_err(unavailable)?;
                    let evidence: &str = row.try_get("evidence").map_err(unavailable)?;
                    Ok::<_, ProblemCode>(CorrectionEntry {
                        receipt_id: receipt
                            .parse()
                            .map_err(|_| ProblemCode::LookupUnavailable)?,
                        issue_receipt_id: issue
                            .map(str::parse)
                            .transpose()
                            .map_err(|_| ProblemCode::LookupUnavailable)?,
                        kind: row.try_get("kind").map_err(unavailable)?,
                        occurred_at: at.parse().map_err(|_| ProblemCode::LookupUnavailable)?,
                        evidence: JsonObject::parse(evidence.as_bytes())?,
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            tx.commit().await.map_err(problem)?;
            Ok(entries)
        })
    }
}
