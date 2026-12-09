use billium_core::{DecimalId, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_documents::{
    DeliveryAttempt, ReadyRender, RenderDocumentInput, RenderSelector, RequestRender, StoredBlob,
};
use billium_platform::{AppliedCommand, FinancialCommand, OperationClass, OutboxEvent};
use serde::{Deserialize, Serialize};

use super::{DocumentMutation, accepted, catalog::load_profile, decode, issue::load_document};
use crate::{
    TenantTx,
    adapters::{control_receipt::with_prefix, receipt::unavailable, receivables::write_error},
};

pub(super) const RENDER_MODULES: &[&str] = &["platform", "ledger", "documents"];

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RenderRequestReceipt {
    pub(super) render_request_ref: PrefixedUlid,
    pub(super) render_key_digest: String,
}

impl DocumentMutation for RequestRender {
    const KIND: &'static str = "documents.render.request.v1";

    async fn apply(
        self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        self.validate()?;
        load_document(tx, &self.legal_document_ref)
            .await?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        let id = with_prefix(command.id(), "rnd")?;
        let inserted = sqlx::query(
            "INSERT INTO billium_document_render_request
             (id,document_id,render_key_digest,template_id,locale,requested_at,body)
             VALUES ($1,$2,$3,$4,$5,$6::text::timestamptz,$7)
             ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,render_key_digest)
             DO NOTHING",
        )
        .bind(id.as_str())
        .bind(self.legal_document_ref.as_str())
        .bind(command.digest())
        .bind(&self.template.name)
        .bind(&self.locale)
        .bind(at.to_string())
        .bind(command.input().canonical()?)
        .execute(tx.conn())
        .await
        .map_err(write_error)?
        .rows_affected()
            == 1;
        let reference: String = sqlx::query_scalar(
            "SELECT id FROM billium_document_render_request WHERE render_key_digest=$1",
        )
        .bind(command.digest())
        .fetch_one(tx.conn())
        .await
        .map_err(unavailable)?;
        let receipt = RenderRequestReceipt {
            render_request_ref: parse_id("rnd", &reference)?,
            render_key_digest: command.digest().into(),
        };
        let result = accepted("documents.render.requested", &receipt)?;
        if inserted {
            return publish(result, command, at, Self::KIND);
        }
        Ok(result)
    }
}

pub(super) async fn load_input(
    tx: &mut TenantTx,
    reference: &PrefixedUlid,
) -> Result<RenderDocumentInput, ProblemCode> {
    let (body, snapshot): (String, String) = sqlx::query_as(
        "SELECT r.body,f.body FROM billium_document_render_request r
         JOIN billium_document_legal d ON d.id=r.document_id
         JOIN billium_document_finalization f ON f.id=d.finalization_id
         WHERE r.id=$1",
    )
    .bind(reference.as_str())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::ReferenceUnknown)?;
    let request: RequestRender = decode(&body)?;
    let document = load_document(tx, &request.legal_document_ref)
        .await?
        .ok_or(ProblemCode::ReferenceUnknown)?;
    let finalization: billium_documents::DocumentFinalization = decode(&snapshot)?;
    let profile = load_profile(tx, &finalization.profile_ref, finalization.profile_version).await?;
    Ok(RenderDocumentInput {
        request,
        document,
        finalization,
        profile,
    })
}

#[derive(Serialize, Deserialize)]
pub(super) struct AttachRender {
    pub(super) request: PrefixedUlid,
    pub(super) blob: StoredBlob,
}

impl DocumentMutation for AttachRender {
    const KIND: &'static str = "documents.render.attach.v1";
    const CLASS: OperationClass = OperationClass::FrozenIntentCompletion;

    async fn apply(
        self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        if self.blob.blob_ref != with_prefix(&self.request, "blb")? {
            return Err(ProblemCode::ValidationInvalid);
        }
        let inserted = sqlx::query(
            "INSERT INTO billium_document_render_blob
             (id,request_id,output_digest,content_type,byte_size,attached_at)
             SELECT $1,id,$3,$4,$5,$6::text::timestamptz
             FROM billium_document_render_request WHERE id=$2
             ON CONFLICT (request_id) DO NOTHING",
        )
        .bind(self.blob.blob_ref.as_str())
        .bind(self.request.as_str())
        .bind(&self.blob.output_digest)
        .bind(&self.blob.content_type)
        .bind(self.blob.byte_size.get())
        .bind(at.to_string())
        .execute(tx.conn())
        .await
        .map_err(write_error)?
        .rows_affected()
            == 1;
        let ready = ready_by_request(tx, &self.request)
            .await?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        if ready.blob != self.blob {
            return Err(ProblemCode::IdempotencyConflict);
        }
        let result = accepted("documents.render.ready", &ready)?;
        if inserted {
            return publish(result, command, at, "documents.render.ready.v1");
        }
        Ok(result)
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct QueueDelivery {
    pub(super) request: PrefixedUlid,
    pub(super) channel: String,
}

impl DocumentMutation for QueueDelivery {
    const KIND: &'static str = "documents.delivery.queue.v1";

    async fn apply(
        self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        at: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let render = ready_by_request(tx, &self.request)
            .await?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        let attempt = DeliveryAttempt {
            attempt_ref: with_prefix(command.id(), "dly")?,
            render,
            channel: self.channel,
            queued_at: at,
        };
        sqlx::query(
            "INSERT INTO billium_document_delivery (id,request_id,channel,queued_at)
             VALUES ($1,$2,$3,$4::text::timestamptz)",
        )
        .bind(attempt.attempt_ref.as_str())
        .bind(self.request.as_str())
        .bind(&attempt.channel)
        .bind(at.to_string())
        .execute(tx.conn())
        .await
        .map_err(write_error)?;
        let result = accepted("documents.delivery.queued", &attempt)?;
        publish(result, command, at, "documents.delivery.queued.v1")
    }
}

fn publish(
    mut result: AppliedCommand,
    command: &FinancialCommand,
    at: UtcTimestamp,
    topic: &str,
) -> Result<AppliedCommand, ProblemCode> {
    result.events.push(OutboxEvent {
        id: with_prefix(command.id(), "evt")?,
        topic: topic.into(),
        occurred_at: at,
        payload: result.body.clone(),
    });
    Ok(result)
}

type ReadyRow = (String, String, String, String, String, String, i64);

fn parse_id(prefix: &str, value: &str) -> Result<PrefixedUlid, ProblemCode> {
    PrefixedUlid::parse_with_prefix(prefix, value).map_err(|_| ProblemCode::LookupUnavailable)
}

fn ready_render(row: ReadyRow) -> Result<ReadyRender, ProblemCode> {
    let (render, key, document, blob, output_digest, content_type, size) = row;
    Ok(ReadyRender {
        render_request_ref: parse_id("rnd", &render)?,
        render_key_digest: key,
        legal_document_ref: parse_id("doc", &document)?,
        blob: StoredBlob {
            blob_ref: parse_id("blb", &blob)?,
            output_digest,
            content_type,
            byte_size: DecimalId::new(size).map_err(|_| ProblemCode::LookupUnavailable)?,
        },
    })
}

pub(super) async fn ready_by_request(
    tx: &mut TenantTx,
    request: &PrefixedUlid,
) -> Result<Option<ReadyRender>, ProblemCode> {
    let row = sqlx::query_as(
        "SELECT r.id,r.render_key_digest,r.document_id,b.id,b.output_digest,b.content_type,b.byte_size
         FROM billium_document_render_request r JOIN billium_document_render_blob b ON b.request_id=r.id
         WHERE r.id=$1",
    )
    .bind(request.as_str())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    row.map(ready_render).transpose()
}

pub(super) async fn select_ready(
    tx: &mut TenantTx,
    selector: &RenderSelector,
) -> Result<Option<ReadyRender>, ProblemCode> {
    let row = sqlx::query_as(
        "SELECT r.id,r.render_key_digest,r.document_id,b.id,b.output_digest,b.content_type,b.byte_size
         FROM billium_document_render_request r JOIN billium_document_render_blob b ON b.request_id=r.id
         WHERE r.document_id=$1 AND r.template_id=$2 AND r.locale=$3 AND ($4::text IS NULL OR r.id=$4)
         ORDER BY r.requested_at DESC,r.id DESC LIMIT 1",
    )
    .bind(selector.document_ref.as_str())
    .bind(&selector.template_id)
    .bind(&selector.locale)
    .bind(selector.render_request_ref.as_ref().map(PrefixedUlid::as_str))
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    row.map(ready_render).transpose()
}
