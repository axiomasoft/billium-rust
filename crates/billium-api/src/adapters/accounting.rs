use super::{BODY_LIMIT, sign_outcome, signature};
use axum::{
    Router,
    body::to_bytes,
    extract::{Path, Query, Request, State},
    http::header,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use billium_core::{DecimalId, ProblemCode, ProblemDetails, scan_json_strict};
use billium_finbridge::{AckFacts, FactPage, FactWatermark, ReadBalance, ReadFacts};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{PgStore, TenantScope};
use billium_wire::{Ed25519Signer, Ed25519Verifier, WIRE_SIGNATURE_HEADER, sign_json, verify_json};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc};

/// Host-provisioned exporter grant shared by the compatibility and neutral routes.
pub struct AccountingSubscriber {
    store: PgStore,
    scope: TenantScope,
    subscriber: String,
    verifier: Ed25519Verifier,
    signer: Ed25519Signer,
}

impl AccountingSubscriber {
    /// Bind one stable subscription to its own ingress keys and scoped PG store.
    pub fn new(
        store: PgStore,
        scope: TenantScope,
        subscriber: String,
        verifier: Ed25519Verifier,
        signer: Ed25519Signer,
    ) -> Result<Self, ProblemCode> {
        if subscriber.is_empty() || subscriber.len() > 200 || subscriber.contains('\0') {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(Self {
            store,
            scope,
            subscriber,
            verifier,
            signer,
        })
    }

    fn envelope(&self, schema: &str) -> Value {
        let (tenant, installation, seller, environment) = self.scope.parts();
        json!({"schema":schema,"tenantRef":tenant,"installationRef":installation,"sellerRef":seller,"environment":environment,"subscriberRef":self.subscriber})
    }

    /// Build a signed hint from the committed head. Pull and ack are independent of delivery.
    pub async fn wakeup(&self) -> Result<(i64, Vec<u8>, String), ProblemDetails> {
        let head = self.store.execute(&self.scope, FactWatermark).await?;
        let mut body = self.envelope("billium.accounting.wakeup.v1");
        body["cursorSeq"] = json!(head.to_string());
        let (bytes, signature) = self.signed(&body)?;
        Ok((head, bytes, signature))
    }

    fn signed(&self, body: &Value) -> Result<(Vec<u8>, String), ProblemCode> {
        let bytes = scan_json_strict(body.to_string().as_bytes())
            .and_then(|d| d.canonical_bytes())
            .map_err(|_| ProblemCode::LookupUnavailable)?;
        let signature =
            sign_json(&self.signer, &bytes).map_err(|_| ProblemCode::LookupUnavailable)?;
        Ok((bytes, signature))
    }

    fn archive(&self, range: Value, page: FactPage) -> Result<Response, ProblemCode> {
        let mut bytes = Vec::new();
        for row in page.envelopes {
            bytes.extend(row);
            bytes.push(b'\n');
        }
        let mut manifest = range;
        manifest["schema"] = json!("billium.accounting.archive.v1");
        manifest["sha256"] = json!(format!("sha256:{:x}", Sha256::digest(&bytes)));
        let (canonical, sig) = self.signed(&manifest)?;
        Ok((
            [
                (header::CONTENT_TYPE.as_str(), "application/x-ndjson"),
                ("x-billium-manifest", &URL_SAFE_NO_PAD.encode(canonical)),
                (WIRE_SIGNATURE_HEADER, &sig),
            ],
            bytes,
        )
            .into_response())
    }
}

/// Producer endpoints. Every alias dispatches to the same subscriber and handlers.
pub fn accounting_router(service: Arc<AccountingSubscriber>) -> Router {
    Router::new()
        .route("/api/v1/aifina/facts", get(read))
        .route("/api/v1/aifina/reconciliation/account-62", get(read))
        .route(
            "/billium/v1/sellers/{sellerRef}/accounting/reconciliation/subledger-balance",
            get(read),
        )
        .route("/api/v1/aifina/cursors/ack", post(ack))
        .route(
            "/billium/v1/sellers/{sellerRef}/accounting/facts",
            get(read),
        )
        .route(
            "/billium/v1/sellers/{sellerRef}/accounting/facts.jcs.ndjson",
            get(read),
        )
        .route(
            "/billium/v1/sellers/{sellerRef}/accounting/cursors/ack",
            post(ack),
        )
        .with_state(service)
}

type Seller = Path<HashMap<String, String>>;

fn check_seller(service: &AccountingSubscriber, seller: &Seller) -> Result<(), ProblemCode> {
    if seller
        .get("sellerRef")
        .is_some_and(|s| s != service.scope.parts().2)
    {
        return Err(ProblemCode::AuthDenied);
    }
    Ok(())
}

async fn read(
    State(service): State<Arc<AccountingSubscriber>>,
    seller: Seller,
    req: Request,
) -> Response {
    let outcome = read_page(&service, &seller, req).await;
    let mut response = outcome.unwrap_or_else(|p| sign_outcome(&service.signer, Err(p)));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

async fn read_page(
    service: &AccountingSubscriber,
    seller: &Seller,
    req: Request,
) -> Result<Response, ProblemDetails> {
    let uri = req.uri();
    let mut context = service.envelope("billium.accounting.request.v1");
    context["method"] = json!("GET");
    context["target"] = json!(uri.path_and_query().map(|pq| pq.as_str()));
    verify_json(
        &service.verifier,
        signature(&req)?,
        context.to_string().as_bytes(),
    )
    .map_err(|_| ProblemCode::AuthUnauthenticated)?;
    check_seller(service, seller)?;
    if uri.path().ends_with("/subledger-balance") || uri.path().ends_with("/account-62") {
        let Query(query) =
            Query::<ReadBalance>::try_from_uri(uri).map_err(|_| ProblemCode::ValidationInvalid)?;
        let snapshot = service.store.execute(&service.scope, query).await?;
        return Ok(sign_outcome(&service.signer, Ok((200, json!(snapshot)))));
    }
    let Query(query) =
        Query::<ReadFacts>::try_from_uri(uri).map_err(|_| ProblemCode::ValidationInvalid)?;
    let page = service.store.execute(&service.scope, query).await?;
    let mut response = service.envelope("billium.accounting.page.v1");
    response["afterCursor"] = json!(query.after_cursor.to_string());
    response["throughCursor"] = json!(page.through.to_string());
    response["limit"] = json!(query.limit);
    response["count"] = json!(page.envelopes.len());
    if uri.path().ends_with(".jcs.ndjson") {
        return Ok(service.archive(response, page)?);
    }
    let facts: Result<Vec<Value>, _> = page
        .envelopes
        .iter()
        .map(|row| serde_json::from_slice(row))
        .collect();
    response["facts"] = json!(facts.map_err(|_| ProblemCode::LookupUnavailable)?);
    Ok(sign_outcome(&service.signer, Ok((200, response))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Ack {
    schema: String,
    tenant_ref: String,
    installation_ref: String,
    seller_ref: String,
    environment: String,
    subscriber_ref: String,
    acked_cursor_seq: DecimalId,
}

async fn ack(
    State(service): State<Arc<AccountingSubscriber>>,
    seller: Seller,
    req: Request,
) -> Response {
    let outcome = async {
        let sig = signature(&req)?.to_owned();
        let body = to_bytes(req.into_body(), BODY_LIMIT)
            .await
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        let (_, doc) = verify_json(&service.verifier, &sig, &body)
            .map_err(|_| ProblemCode::AuthUnauthenticated)?;
        check_seller(&service, &seller)?;
        let ack: Ack = doc.decode().map_err(|_| ProblemCode::ValidationInvalid)?;
        if (
            ack.tenant_ref.as_str(),
            ack.installation_ref.as_str(),
            ack.seller_ref.as_str(),
            ack.environment.as_str(),
        ) != service.scope.parts()
            || ack.subscriber_ref != service.subscriber
        {
            return Err(ProblemCode::AuthDenied.into());
        }
        if ack.schema != "billium.accounting.ack.v1" {
            return Err(ProblemCode::SchemaUnsupported.into());
        }
        let through = service
            .store
            .dispatch(
                &service.scope,
                &ack.acked_cursor_seq.to_string(),
                AckFacts {
                    subscriber: ack.subscriber_ref,
                    through: ack.acked_cursor_seq,
                },
            )
            .await?;
        let mut receipt = service.envelope("billium.accounting.ack_receipt.v1");
        receipt["ackedCursorSeq"] = json!(through);
        Ok((200, receipt))
    }
    .await;
    sign_outcome(&service.signer, outcome)
}
