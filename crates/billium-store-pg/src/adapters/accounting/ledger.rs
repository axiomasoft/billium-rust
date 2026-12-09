use super::{Source, field, minor, original, unavailable};
use crate::{TenantTx, adapters::receivables::invoice_money};
use billium_core::{PrefixedUlid, ProblemCode};
use billium_platform::OutboxEvent;
use serde_json::{Value, json};
use sqlx::Row;

pub(super) async fn sources(
    tx: &mut TenantTx,
    receipt: &PrefixedUlid,
    event: &OutboxEvent,
) -> Result<Vec<Source>, ProblemCode> {
    let body: Value = event.payload.decode()?;
    let mut result = Vec::new();
    if event.topic == "allocation.applied.v1"
        || (event.topic == "credit_note.issued.v1" && body["lines"].is_array())
    {
        // Includes partial reversals embedded in a multi-line credit or refund release.
        let rows = sqlx::query(
            "SELECT a.id,a.reverses_id,a.placed_minor,a.reversed_minor,a.currency,o.customer_ref
            FROM billium_allocation a JOIN billium_obligation o ON o.id=a.obligation_id
            WHERE a.receipt_id=$1 ORDER BY a.part",
        )
        .bind(receipt.as_str())
        .fetch_all(tx.conn())
        .await
        .map_err(unavailable)?;
        for row in rows {
            let reversed: Option<String> = row.try_get("reverses_id").map_err(unavailable)?;
            let placed: i64 = row.try_get("placed_minor").map_err(unavailable)?;
            let (kind, amount, link) = if let Some(target) = reversed {
                let prior =
                    original(tx, &target, &["allocation.applied", "allocation.reversed"]).await?;
                let reversed: i64 = row.try_get("reversed_minor").map_err(unavailable)?;
                (
                    "allocation.reversed",
                    reversed
                        .checked_sub(placed)
                        .ok_or(ProblemCode::ValidationInvalid)?,
                    Some(prior),
                )
            } else {
                ("allocation.applied", placed, None)
            };
            result.push(Source {
                kind,
                aggregate: row.try_get("id").map_err(unavailable)?,
                revision: 1,
                buyer: row.try_get("customer_ref").map_err(unavailable)?,
                money: invoice_money(amount, row.try_get("currency").map_err(unavailable)?)?,
                original: link,
                metadata: json!({"settlementChannel":"none"}),
            });
        }
    }
    if event.topic == "allocation.applied.v1" {
        return Ok(result);
    }

    // Reallocation emits a batch of credit notes with the obligation as the link.
    if let Some(notes) = body["credit_notes"].as_array() {
        for note in notes {
            let invoice: Option<String> = sqlx::query_scalar("SELECT i.invoice_ref FROM billium_invoice i
                JOIN billium_invoice_line l ON l.invoice_id=i.id JOIN billium_obligation o ON o.id=l.obligation_id
                WHERE o.billing_account_ref=$1 AND o.obligation_ref=$2 AND i.status<>'draft'")
                .bind(field(&body,"billing_account_ref")?).bind(field(note,"obligation_ref")?)
                .fetch_optional(tx.conn()).await.map_err(unavailable)?;
            let invoice = invoice.ok_or(ProblemCode::RecoveryRequired)?;
            result.push(
                receivable(
                    tx,
                    &body,
                    &invoice,
                    "credit_note.issued",
                    field(note, "credit_note_ref")?,
                    minor(note, "amount_minor")?,
                )
                .await?,
            );
        }
        return Ok(result);
    }
    let invoice = field(&body, "invoice_ref")?;
    let (kind, reference, amount) = match event.topic.as_str() {
        "invoice.issued.v1" => ("invoice.issued", invoice, minor(&body, "total_minor")?),
        "credit_note.issued.v1" => {
            let lines = body["lines"]
                .as_array()
                .ok_or(ProblemCode::ValidationInvalid)?;
            let amount = lines.iter().try_fold(0i64, |sum, line| {
                sum.checked_add(minor(line, "amount_minor")?)
                    .ok_or(ProblemCode::ValidationInvalid)
            })?;
            (
                "credit_note.issued",
                field(&body, "credit_note_ref")?,
                amount,
            )
        }
        _ => (
            "write_off.recorded",
            field(&body, "correction_ref")?,
            minor(&body, "amount_minor")?,
        ),
    };
    if amount > 0 {
        result.push(receivable(tx, &body, invoice, kind, reference, amount).await?);
    }
    Ok(result)
}

async fn receivable(
    tx: &mut TenantTx,
    body: &Value,
    invoice: &str,
    kind: &'static str,
    reference: &str,
    amount: i64,
) -> Result<Source, ProblemCode> {
    let (id, buyer, snapshot): (String, String, String) = sqlx::query_as(
        "SELECT id,customer_ref,snapshot FROM billium_invoice
        WHERE billing_account_ref=$1 AND invoice_ref=$2",
    )
    .bind(field(body, "billing_account_ref")?)
    .bind(invoice)
    .fetch_one(tx.conn())
    .await
    .map_err(unavailable)?;
    let (aggregate, revision, link) = if kind == "invoice.issued" {
        (
            id,
            body["revision"]
                .as_i64()
                .ok_or(ProblemCode::ValidationInvalid)?,
            None,
        )
    } else {
        (
            reference.to_owned(),
            1,
            Some(original(tx, &id, &["invoice.issued"]).await?),
        )
    };
    let mut metadata: Value =
        serde_json::from_str(&snapshot).map_err(|_| ProblemCode::ValidationInvalid)?;
    if kind != "invoice.issued" {
        // Issue-specific dates and settlement details do not describe the correction.
        metadata = json!({"taxContext":metadata.get("taxContext")});
        if metadata["taxContext"].is_null() {
            metadata = json!({});
        }
    }
    metadata["settlementChannel"] = json!("none");
    Ok(Source {
        kind,
        aggregate,
        revision,
        buyer,
        money: invoice_money(amount, field(body, "currency")?)?,
        original: link,
        metadata,
    })
}
