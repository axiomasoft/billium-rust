use billium_core::{DecimalId, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_documents::{
    AllocatedNumber, DocumentFinalization, DocumentSeries, DocumentType, IssueDocumentCreditNote,
    IssueInvoiceDocument, IssueLegalDocument, LegalDocument,
};
use billium_ledger::{InvoiceTotals, IssueInvoice, valid_digest};
use billium_platform::{AppliedCommand, FinancialCommand, JsonObject, OutboxEvent};
use serde_json::Value;

use super::{DocumentMutation, catalog::load_profile, decode};
use crate::{
    TenantTx,
    adapters::{
        receipt::unavailable,
        receivables::{part_id, write_document_ledger, write_error},
    },
};

impl DocumentMutation for IssueInvoiceDocument {
    const KIND: &'static str = "documents.legal_document.issue.v1";

    async fn apply(
        self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let basis = load_basis(
            tx,
            &self.document,
            DocumentType::Invoice,
            &self.ledger.invoice_ref,
        )
        .await?;
        let mut ledger = write_document_ledger(tx, command, &self.ledger, at).await?;
        verify_invoice_lines(tx, &self.ledger, &basis).await?;
        for event in &mut ledger.events {
            let mut payload: Value = event.payload.decode()?;
            payload["legal_document_ref"] =
                Value::String(self.document.legal_document_ref.to_string());
            event.payload = JsonObject::encode(&payload)?;
        }
        issue(tx, command, at, self.document, basis, None, ledger).await
    }
}

impl DocumentMutation for IssueDocumentCreditNote {
    const KIND: &'static str = "documents.correction.credit_note.v1";

    async fn apply(
        mut self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let original = load_document(tx, &self.original_legal_document_ref)
            .await?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        if original.document_type != DocumentType::Invoice
            || original.economic_ref != self.ledger.invoice_ref
            || self
                .ledger
                .legal_document_ref
                .as_deref()
                .is_some_and(|reference| reference != self.document.legal_document_ref.as_str())
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        let basis = load_basis(
            tx,
            &self.document,
            DocumentType::CreditNote,
            &self.ledger.credit_note_ref,
        )
        .await?;
        if basis.totals.total().currency != original.total.currency {
            return Err(ProblemCode::MoneyCurrencyMismatch);
        }
        if basis.snapshot.lines.len() != self.ledger.lines.len()
            || !basis
                .snapshot
                .lines
                .iter()
                .zip(&self.ledger.lines)
                .all(|(frozen, credited)| {
                    frozen.obligation_ref == credited.obligation_ref
                        && frozen
                            .net
                            .checked_add(frozen.tax)
                            .is_ok_and(|gross| gross == credited.money)
                })
        {
            return Err(ProblemCode::InvoiceFrozen);
        }
        self.ledger.legal_document_ref = Some(self.document.legal_document_ref.to_string());
        let ledger = write_document_ledger(tx, command, &self.ledger, at).await?;
        issue(
            tx,
            command,
            at,
            self.document,
            basis,
            Some(self.original_legal_document_ref),
            ledger,
        )
        .await
    }
}

struct ApprovedBasis {
    snapshot: DocumentFinalization,
    totals: InvoiceTotals,
    legal_entity_revision: DecimalId,
}

async fn load_basis(
    tx: &mut TenantTx,
    input: &IssueLegalDocument,
    kind: DocumentType,
    economic_ref: &str,
) -> Result<ApprovedBasis, ProblemCode> {
    if input.legal_document_ref.prefix() != "doc"
        || input.series_ref.prefix() != "ser"
        || !valid_digest(&input.approved_snapshot_digest)
    {
        return Err(ProblemCode::ValidationInvalid);
    }
    let (body, digest): (String, String) = sqlx::query_as(
        "SELECT body,approved_snapshot_digest FROM billium_document_finalization WHERE id=$1",
    )
    .bind(input.finalization_ref.as_str())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::ReferenceUnknown)?;
    let snapshot: DocumentFinalization = decode(&body)?;
    if snapshot.document_type != kind
        || snapshot.economic_ref != economic_ref
        || digest != input.approved_snapshot_digest
    {
        return Err(ProblemCode::InvoiceFrozen);
    }
    let profile = load_profile(tx, &snapshot.profile_ref, snapshot.profile_version).await?;
    Ok(ApprovedBasis {
        totals: snapshot.totals()?,
        snapshot,
        legal_entity_revision: profile.legal_entity_revision,
    })
}

async fn verify_invoice_lines(
    tx: &mut TenantTx,
    invoice: &IssueInvoice,
    basis: &ApprovedBasis,
) -> Result<(), ProblemCode> {
    // The ledger participant already holds locks on these obligations and this invoice.
    let lines: Vec<(String, String, i64, i64)> = sqlx::query_as(
        "SELECT o.obligation_ref,l.currency,l.amount_minor,l.tax_minor
         FROM billium_invoice i JOIN billium_invoice_line l ON l.invoice_id=i.id
         JOIN billium_obligation o ON o.id=l.obligation_id
         WHERE i.invoice_ref=$1 AND i.billing_account_ref=$2 ORDER BY l.position",
    )
    .bind(&invoice.invoice_ref)
    .bind(&invoice.billing_account_ref)
    .fetch_all(tx.conn())
    .await
    .map_err(unavailable)?;
    if lines.len() != basis.snapshot.lines.len()
        || !lines.iter().zip(&basis.snapshot.lines).all(
            |((reference, currency, gross, tax), frozen)| {
                *reference == frozen.obligation_ref
                    && currency == frozen.net.currency.as_str()
                    && *tax == frozen.tax.minor
                    && frozen
                        .net
                        .checked_add(frozen.tax)
                        .is_ok_and(|amount| amount.minor == *gross)
            },
        )
    {
        return Err(ProblemCode::InvoiceFrozen);
    }
    Ok(())
}

pub(super) async fn load_document(
    tx: &mut TenantTx,
    reference: &PrefixedUlid,
) -> Result<Option<LegalDocument>, ProblemCode> {
    let body: Option<String> =
        sqlx::query_scalar("SELECT body FROM billium_document_legal WHERE id=$1")
            .bind(reference.as_str())
            .fetch_optional(tx.conn())
            .await
            .map_err(unavailable)?;
    body.as_deref().map(decode).transpose()
}

async fn issue(
    tx: &mut TenantTx,
    command: &FinancialCommand,
    at: UtcTimestamp,
    input: IssueLegalDocument,
    basis: ApprovedBasis,
    original: Option<PrefixedUlid>,
    ledger: AppliedCommand,
) -> Result<AppliedCommand, ProblemCode> {
    // Issuance always takes the series lock after the ledger obligation and invoice locks.
    let (id, body, next): (String, String, i64) = sqlx::query_as(
        "SELECT id,body,next_number FROM billium_document_series
         WHERE series_ref=$1 AND period_key=$2 FOR UPDATE",
    )
    .bind(input.series_ref.as_str())
    .bind(&input.period_key)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::ReferenceUnknown)?;
    let series: DocumentSeries = decode(&body)?;
    if series.document_type != basis.snapshot.document_type
        || series.legal_entity_revision != basis.legal_entity_revision
    {
        return Err(ProblemCode::ValidationInvalid);
    }
    let following = next.checked_add(1).ok_or(ProblemCode::ValidationInvalid)?;
    let sequence_number = DecimalId::new(next).map_err(|_| ProblemCode::LookupUnavailable)?;
    let legal_number = series.legal_number(sequence_number);
    sqlx::query("UPDATE billium_document_series SET next_number=$2 WHERE id=$1")
        .bind(id)
        .bind(following)
        .execute(tx.conn())
        .await
        .map_err(write_error)?;

    let legacy: i64 = sqlx::query_scalar("SELECT nextval('billium_legal_doc_id')")
        .fetch_one(tx.conn())
        .await
        .map_err(unavailable)?;
    let document = LegalDocument {
        billium_legal_doc_id: DecimalId::new(legacy).map_err(|_| ProblemCode::LookupUnavailable)?,
        receipt_ref: format!("legal-issue:{}", input.legal_document_ref),
        legal_document_ref: input.legal_document_ref,
        document_type: basis.snapshot.document_type,
        economic_ref: basis.snapshot.economic_ref,
        document_revision: input.document_revision,
        original_legal_document_ref: original,
        finalization_ref: input.finalization_ref,
        approved_snapshot_digest: input.approved_snapshot_digest,
        number: AllocatedNumber {
            series_ref: input.series_ref,
            period_key: input.period_key,
            sequence_number,
            legal_number,
            issued_at: at,
        },
        subtotal: basis.totals.subtotal(),
        tax: basis.totals.tax(),
        total: basis.totals.total(),
    };
    let body = JsonObject::encode(&document)?;
    persist(tx, command, &document, &body).await?;
    let mut events = ledger.events;
    events.push(OutboxEvent {
        id: part_id(command, "evt", 1, at)?,
        topic: "documents.legal_document.issued.v1".into(),
        occurred_at: at,
        payload: body.clone(),
    });
    let class = match document.document_type {
        DocumentType::Invoice => "documents.legal_document.issued",
        DocumentType::CreditNote => "documents.correction.credit_note.issued",
    };
    Ok(AppliedCommand {
        class: class.into(),
        body,
        events,
    })
}

async fn persist(
    tx: &mut TenantTx,
    command: &FinancialCommand,
    document: &LegalDocument,
    body: &JsonObject,
) -> Result<(), ProblemCode> {
    sqlx::query(
        "INSERT INTO billium_document_legal
         (id,billium_legal_doc_id,document_type,economic_ref,document_revision,original_legal_document_ref,
          finalization_id,approved_snapshot_digest,receipt_id,legal_number,body)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(document.legal_document_ref.as_str()).bind(document.billium_legal_doc_id.get())
    .bind(document.document_type.as_str()).bind(&document.economic_ref).bind(document.document_revision.get())
    .bind(document.original_legal_document_ref.as_ref().map(PrefixedUlid::as_str))
    .bind(document.finalization_ref.as_str()).bind(&document.approved_snapshot_digest)
    .bind(command.id().as_str()).bind(&document.number.legal_number).bind(body.canonical()?)
    .execute(tx.conn()).await.map_err(write_error)?;

    let number = &document.number;
    sqlx::query(
        "INSERT INTO billium_document_number_journal (document_id,series_ref,period_key,sequence_number,body)
         VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(document.legal_document_ref.as_str()).bind(number.series_ref.as_str())
    .bind(&number.period_key).bind(number.sequence_number.get())
    .bind(JsonObject::encode(number)?.canonical()?)
    .execute(tx.conn()).await.map_err(write_error)?;
    Ok(())
}
