use billium_core::{ProblemCode, UtcTimestamp};
use billium_documents::{
    DocumentCommand, ReadRender, RecordDocumentDeliveryAttempt, RenderDocument, RequestRender,
};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::PgDocumentRendering;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{LedgerHost, Outcome, request_id};

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
enum Command {
    RequestRender(RequestRender),
    RecordDeliveryAttempt(RecordDocumentDeliveryAttempt),
}

pub(super) async fn dispatch(
    host: &LedgerHost,
    documents: Option<&PgDocumentRendering>,
    body: &Value,
) -> Outcome {
    let docs = documents.ok_or(ProblemCode::SchemaUnsupported)?;
    let key = body["idempotencyKey"]
        .as_str()
        .ok_or(ProblemCode::ValidationInvalid)?;
    let command = serde_json::from_value(body["command"].clone())
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let now = jiff::Timestamp::now();
    let at = timestamp(now)?;
    let id = request_id(now, "cmd")?;
    let context = &host.context.financial;
    let (schema, result) = match command {
        Command::RequestRender(input) => {
            let ready = docs
                .dispatch(
                    context,
                    key,
                    RenderDocument {
                        request: DocumentCommand { id, at, input },
                        completion_id: request_id(now, "cmd")?,
                    },
                )
                .await?;
            ("documents.render.ready.v1", json!(ready))
        }
        Command::RecordDeliveryAttempt(input) => {
            let attempt = docs
                .dispatch(context, key, DocumentCommand { id, at, input })
                .await?;
            ("documents.delivery.queued.v1", json!(attempt))
        }
    };
    Ok((200, host.envelope(schema, json!({"result":result}))?))
}

pub(super) async fn read(
    host: &LedgerHost,
    documents: Option<&PgDocumentRendering>,
    body: &Value,
) -> Outcome {
    let docs = documents.ok_or(ProblemCode::SchemaUnsupported)?;
    let selector = serde_json::from_value(body["selector"].clone())
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let query = ReadRender {
        selector,
        at: timestamp(jiff::Timestamp::now())?,
    };
    let grant = docs
        .execute(&host.context.financial.scope, query)
        .await?
        .ok_or(ProblemCode::ReferenceUnknown)?;
    let ready = grant.render;
    let result = json!({
        "renderRequestRef": ready.render_request_ref,
        "legalDocumentRef": ready.legal_document_ref,
        "blobRef": ready.blob.blob_ref,
        "outputDigest": ready.blob.output_digest,
        "contentType": ready.blob.content_type,
        "byteSize": ready.blob.byte_size,
        "temporaryUrl": grant.temporary_url,
        "expiresAt": grant.expires_at
    });
    Ok((
        200,
        host.envelope("documents.render.read.v1", json!({"result":result}))?,
    ))
}

fn timestamp(now: jiff::Timestamp) -> Result<UtcTimestamp, ProblemCode> {
    format!("{now:.6}")
        .parse()
        .map_err(|_| ProblemCode::LookupUnavailable)
}
