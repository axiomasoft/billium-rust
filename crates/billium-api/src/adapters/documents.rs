use billium_core::{DecimalId, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_documents::{
    DocumentCommand, ReadRender, RecordDocumentDeliveryAttempt, RenderDocument, RenderSelector,
    RequestRender,
};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{PgDocumentRendering, TenantScope};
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

pub(super) type RenderReader = dyn SemanticQuery<
        ReadRender,
        Context = TenantScope,
        Output = Option<billium_documents::ReadRenderResult>,
    >;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LegacySelector {
    document_ref: Option<PrefixedUlid>,
    legal_document_ref: Option<PrefixedUlid>,
    template_id: Option<String>,
    locale: Option<String>,
    ttl_seconds: Option<Value>,
    render_request_ref: Option<PrefixedUlid>,
}

impl TryFrom<LegacySelector> for RenderSelector {
    type Error = ProblemCode;

    fn try_from(selector: LegacySelector) -> Result<Self, ProblemCode> {
        let ttl_seconds = selector
            .ttl_seconds
            .map(|value| {
                let value = value.as_i64().or_else(|| {
                    let text = value.as_str()?;
                    if text.bytes().all(|byte| byte.is_ascii_digit()) {
                        text.parse().ok()
                    } else {
                        None
                    }
                });
                value
                    .filter(|value| (1..=900).contains(value))
                    .and_then(|value| DecimalId::new(value).ok())
                    .ok_or(ProblemCode::ValidationInvalid)
            })
            .transpose()?;
        Ok(Self {
            document_ref: selector
                .document_ref
                .or(selector.legal_document_ref)
                .ok_or(ProblemCode::ValidationInvalid)?,
            template_id: selector.template_id.unwrap_or_else(|| "default".into()),
            locale: selector.locale.unwrap_or_else(|| "en-US".into()),
            ttl_seconds,
            render_request_ref: selector.render_request_ref,
        })
    }
}

pub(super) async fn read(
    host: &LedgerHost,
    reader: Option<&RenderReader>,
    body: &Value,
) -> Outcome {
    let docs = reader.ok_or(ProblemCode::SchemaUnsupported)?;
    let selector: LegacySelector = serde_json::from_value(body["selector"].clone())
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let selector = selector.try_into()?;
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

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
enum LegalCommand {
    RegisterProfile(billium_documents::DocumentProfile),
    CreateSeries(billium_documents::DocumentSeries),
    ApproveFinalization(Box<billium_documents::DocumentFinalization>),
    IssueInvoiceDocument(billium_documents::IssueInvoiceDocument),
    IssueDocumentCreditNote(billium_documents::IssueDocumentCreditNote),
}

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum LegalQuery {
    ReadLegalDocument(billium_core::PrefixedUlid),
    ReadNumberJournal {
        series_ref: billium_core::PrefixedUlid,
        period_key: String,
    },
}

pub(super) async fn legal_command(host: &LedgerHost, body: Value) -> Outcome {
    use super::host::{CommandRequest, decode, identity, receipt};
    let CommandRequest {
        command_key,
        command,
    } = decode(body)?;
    let (id, at) = identity()?;
    let service = billium_store_pg::PgDocuments::new(host.store.clone());
    macro_rules! dispatch {
        ($input:expr) => {
            service
                .dispatch(
                    &host.context.financial,
                    &command_key,
                    DocumentCommand {
                        id,
                        at,
                        input: $input,
                    },
                )
                .await?
        };
    }
    let result = match command {
        LegalCommand::RegisterProfile(input) => dispatch!(input),
        LegalCommand::CreateSeries(input) => dispatch!(input),
        LegalCommand::ApproveFinalization(input) => dispatch!(*input),
        LegalCommand::IssueInvoiceDocument(input) => dispatch!(input),
        LegalCommand::IssueDocumentCreditNote(input) => dispatch!(input),
    };
    receipt(host, result)
}

pub(super) async fn legal_query(host: &LedgerHost, mut body: Value) -> Outcome {
    use super::host::{decode, response};
    use billium_documents::{ReadLegalDocument, ReadNumberJournal};
    let service = billium_store_pg::PgDocuments::new(host.store.clone());
    let scope = &host.context.financial.scope;
    let schema = "documents.legal.result.v1";
    match decode(body["query"].take())? {
        LegalQuery::ReadLegalDocument(id) => response(
            host,
            schema,
            service
                .execute(scope, ReadLegalDocument(id))
                .await?
                .ok_or(ProblemCode::ReferenceUnknown)?,
        ),
        LegalQuery::ReadNumberJournal {
            series_ref,
            period_key,
        } => response(
            host,
            schema,
            service
                .execute(
                    scope,
                    ReadNumberJournal {
                        series_ref,
                        period_key,
                    },
                )
                .await?,
        ),
    }
}
