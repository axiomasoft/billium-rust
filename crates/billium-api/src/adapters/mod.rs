mod accounting;
pub use accounting::{AccountingSubscriber, accounting_router};
mod documents;
mod fiscal;

pub use fiscal::router_with_fiscal;

use crate::{LedgerHost, application::BODY_LIMIT};
use axum::{
    Extension, Router,
    body::to_bytes,
    extract::{Path, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use billium_core::{PrefixedUlid, ProblemCode, ProblemDetails, scan_json_strict};
use billium_store_pg::PgDocumentRendering;
use billium_wire::{WIRE_SIGNATURE_HEADER, sign_json, verify_json};
use serde_json::{Value, json};
use std::sync::Arc;

/// Mount the complete ledger-only profile with a single principal's verified host grant.
pub fn router(host: LedgerHost) -> Router {
    ledger_routes().with_state(Arc::new(host))
}

/// Mount signed document commands and readRender for an embedded document host.
pub fn router_with_documents(host: LedgerHost, documents: PgDocumentRendering) -> Router {
    ledger_routes()
        .route(
            "/billium/v1/sellers/{sellerRef}/document-commands",
            post(seller),
        )
        .layer(Extension(Arc::new(documents)))
        .with_state(Arc::new(host))
}

fn ledger_routes() -> Router<Arc<LedgerHost>> {
    Router::new()
        .route("/billium/live", get(metadata))
        .route("/billium/ready", get(metadata))
        .route("/billium/v1/capabilities", get(metadata))
        .route("/billium/v1/capabilities/v2", get(metadata))
        .route("/billium/v1/sellers/{sellerRef}/observations", post(seller))
        .route("/billium/v1/sellers/{sellerRef}/queries", post(seller))
        .route(
            "/billium/v1/sellers/{sellerRef}/receipts/find",
            post(seller),
        )
}

type Outcome = Result<(u16, Value), ProblemDetails>;

fn signed_response(host: &LedgerHost, outcome: Outcome) -> Response {
    sign_outcome(&host.signer, outcome)
}

fn sign_outcome(signer: &billium_wire::Ed25519Signer, outcome: Outcome) -> Response {
    let (status, mime, value) = match outcome {
        Ok((s, v)) => (s, "application/json", v),
        Err(mut p) => {
            if p.code() == ProblemCode::ReferenceUnknown {
                p = ProblemCode::AuthDenied.into();
            }
            (
                p.code().policy().status,
                "application/problem+json",
                json!(p),
            )
        }
    };
    let Ok(bytes) =
        scan_json_strict(value.to_string().as_bytes()).and_then(|d| d.canonical_bytes())
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(signature) = sign_json(signer, &bytes) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        [
            (header::CONTENT_TYPE.as_str(), mime),
            (WIRE_SIGNATURE_HEADER, &signature),
        ],
        bytes,
    )
        .into_response()
}

fn signature(req: &Request) -> Result<&str, ProblemCode> {
    let mut values = req.headers().get_all(WIRE_SIGNATURE_HEADER).iter();
    let value = values
        .next()
        .and_then(|v| v.to_str().ok())
        .ok_or(ProblemCode::AuthUnauthenticated)?;
    if values.next().is_some() {
        return Err(ProblemCode::AuthUnauthenticated);
    }
    Ok(value)
}

async fn metadata(State(host): State<Arc<LedgerHost>>, req: Request) -> Response {
    let path = req.uri().path().to_owned();
    let message = json!({"method":"GET","path":path}).to_string();
    let verified = signature(&req).and_then(|header| {
        verify_json(&host.verifier, header, message.as_bytes())
            .map(|_| ())
            .map_err(|_| ProblemCode::AuthUnauthenticated)
    });
    if let Err(code) = verified {
        return signed_response(&host, Err(code.into()));
    }
    match path.as_str() {
        "/billium/live" => (StatusCode::OK, [(header::CACHE_CONTROL, "no-store")]).into_response(),
        "/billium/ready" => {
            let code = if host.ready().await.is_ok() {
                StatusCode::OK
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            };
            (code, [(header::CACHE_CONTROL, "no-store")]).into_response()
        }
        _ => signed_response(
            &host,
            host.capabilities(path.ends_with("/v2"))
                .await
                .map(|v| (200, v)),
        ),
    }
}

fn depth(v: &Value) -> usize {
    match v {
        Value::Array(values) => 1 + values.iter().map(depth).max().unwrap_or(0),
        Value::Object(fields) => 1 + fields.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

async fn seller(
    State(host): State<Arc<LedgerHost>>,
    Path(seller): Path<String>,
    documents: Option<Extension<Arc<PgDocumentRendering>>>,
    fiscal: Option<Extension<Arc<fiscal::FiscalHost>>>,
    req: Request,
) -> Response {
    let documents = documents.as_ref().map(|extension| extension.0.as_ref());
    let fiscal = fiscal.as_ref().map(|extension| extension.0.as_ref());
    let outcome = handle(&host, &seller, documents, fiscal, req).await;
    let mut response = signed_response(&host, outcome);
    if documents.is_some() || fiscal.is_some() {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
    }
    response
}

async fn handle(
    host: &LedgerHost,
    seller: &str,
    documents: Option<&PgDocumentRendering>,
    fiscal: Option<&fiscal::FiscalHost>,
    req: Request,
) -> Outcome {
    let sig = signature(&req)?.to_owned();
    let json_type = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .is_some_and(|s| s.eq_ignore_ascii_case("application/json"));
    let expected = match req.uri().path().rsplit('/').next() {
        Some("observations") => "payment.observation.v1",
        Some("fiscal-commands") => "execution.fiscal.command.v1",
        Some("fiscal-work") => "execution.fiscal.work.v1",
        Some("fiscal-read") => "execution.fiscal.read.v1",
        Some("document-commands") => "documents.command.v1",
        Some("queries") => "billium.query.v1",
        _ => "receipt.find.v1",
    };
    let bytes = to_bytes(req.into_body(), BODY_LIMIT)
        .await
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let (_, doc) = verify_json(&host.verifier, &sig, &bytes).map_err(|err| match err {
        billium_wire::WireError::Json(_) => ProblemCode::ValidationInvalid,
        _ => ProblemCode::AuthUnauthenticated,
    })?;
    let canonical = doc
        .canonical_bytes()
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let digest = doc
        .envelope_digest("digest")
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let body: Value = doc.decode().map_err(|_| ProblemCode::ValidationInvalid)?;
    let (_, installation, authorized, env) = host.context.financial.scope.parts();
    if seller != authorized
        || body["sellerRef"] != seller
        || body["installationRef"] != installation
        || body["environment"] != env
    {
        return Err(ProblemCode::AuthDenied.into());
    }
    if !json_type || depth(&body) > 32 {
        return Err(ProblemCode::ValidationInvalid.into());
    }
    if body["schema"] != expected {
        return Err(ProblemCode::SchemaUnsupported.into());
    }
    if body.get("digest").is_some_and(|v| v != &digest) {
        return Err(ProblemCode::ValidationInvalid.into());
    }
    if let Some(fields) = body.as_object() {
        let specific = match expected {
            "billium.query.v1" => Some(["selector", "query"]),
            "documents.command.v1" | "execution.fiscal.command.v1" | "execution.fiscal.work.v1" => {
                Some(["command", "idempotencyKey"])
            }
            "execution.fiscal.read.v1" => Some(["intentId", "digest"]),
            "receipt.find.v1" => Some(["receiptRef", "digest"]),
            _ => None,
        };
        if specific.is_some_and(|allowed| {
            fields.keys().any(|field| {
                !matches!(
                    field.as_str(),
                    "schema" | "installationRef" | "environment" | "sellerRef"
                ) && !allowed.contains(&field.as_str())
            })
        }) {
            return Err(ProblemCode::ValidationInvalid.into());
        }
    }
    match expected {
        "payment.observation.v1" => {
            let now = jiff::Timestamp::now();
            let key = request_id(now, "ibx")?;
            host.observe(
                String::from_utf8(canonical).map_err(|_| ProblemCode::ValidationInvalid)?,
                key.as_str(),
                format!("{now:.6}")
                    .parse()
                    .map_err(|_| ProblemCode::LookupUnavailable)?,
            )
            .await
        }
        "execution.fiscal.command.v1" | "execution.fiscal.work.v1" | "execution.fiscal.read.v1" => {
            fiscal::handle(host, fiscal, expected, &body).await
        }
        "documents.command.v1" => documents::dispatch(host, documents, &body).await,
        "billium.query.v1" if body["query"] == "readRender" => {
            documents::read(host, documents, &body).await
        }
        "billium.query.v1" => Ok((200, host.query(&body).await?)),
        _ => Ok((200, host.receipt(&body).await?)),
    }
}

fn request_id(now: jiff::Timestamp, prefix: &str) -> Result<PrefixedUlid, ProblemCode> {
    let mut high = [0; 2];
    getrandom::fill(&mut high).map_err(|_| ProblemCode::LookupUnavailable)?;
    let milliseconds = now
        .as_millisecond()
        .try_into()
        .map_err(|_| ProblemCode::LookupUnavailable)?;
    let low = getrandom::u64().map_err(|_| ProblemCode::LookupUnavailable)?;
    PrefixedUlid::from_parts(prefix, milliseconds, u16::from_be_bytes(high), low)
        .map_err(|_| ProblemCode::LookupUnavailable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use billium_platform::ObservationGrant;
    use billium_store_pg::{
        BillingSchema, FinancialContext, ObservationContext, PgStore, TenantScope,
    };
    use billium_wire::{Ed25519Signer, Ed25519Verifier};
    use ed25519_dalek::SigningKey;
    use std::{collections::HashMap, error::Error};
    use tower::ServiceExt;

    #[tokio::test]
    async fn liveness_authenticates_the_requested_route_before_checkout()
    -> Result<(), Box<dyn Error>> {
        let key = SigningKey::from_bytes(&[7; 32]);
        let verifier =
            Ed25519Verifier::new(HashMap::from([("client".into(), key.verifying_key())]));
        let signer = Ed25519Signer::new("client".into(), key);
        let signature = sign_json(&signer, br#"{"method":"GET","path":"/billium/live"}"#)?;
        let host = LedgerHost {
            store: PgStore::new(
                sqlx::PgPool::connect_lazy("postgres://localhost/billium")?,
                BillingSchema::new("billing")?,
            ),
            context: ObservationContext {
                financial: FinancialContext {
                    scope: TenantScope::new(
                        "ten_01J00000000000000000000000",
                        "inst-test",
                        "seller-a",
                        "test",
                    )?,
                    session: None,
                },
                grant: ObservationGrant {
                    channel: "payment.observation".into(),
                    source: "embedded-commerz".into(),
                    lineage: "L1".into(),
                    partition: "part-1".into(),
                    origin: None,
                },
            },
            signer: Ed25519Signer::new("server".into(), SigningKey::from_bytes(&[8; 32])),
            verifier,
        };
        let app = router(host);
        for (path, expected) in [("/billium/live", 200), ("/billium/ready", 401)] {
            let request = Request::builder()
                .uri(path)
                .header(WIRE_SIGNATURE_HEADER, &signature)
                .body(Body::empty())?;
            assert_eq!(
                app.clone().oneshot(request).await?.status().as_u16(),
                expected
            );
        }
        Ok(())
    }
}
