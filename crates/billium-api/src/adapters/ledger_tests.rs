use super::*;
use axum::body::Body;
use billium_platform::ObservationGrant;
use billium_store_pg::{BillingSchema, FinancialContext, ObservationContext, PgStore, TenantScope};
use billium_wire::{Ed25519Signer, Ed25519Verifier};
use ed25519_dalek::SigningKey;
use std::{collections::HashMap, error::Error};
use tower::ServiceExt;

fn test_host() -> Result<(LedgerHost, Ed25519Signer), Box<dyn Error>> {
    let key = SigningKey::from_bytes(&[7; 32]);
    let verifier = Ed25519Verifier::new(HashMap::from([("client".into(), key.verifying_key())]));
    let signer = Ed25519Signer::new("client".into(), key);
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
    Ok((host, signer))
}

#[tokio::test]
async fn legacy_client_reads_render_through_signed_queries() -> Result<(), Box<dyn Error>> {
    use billium_core::{DecimalId, UtcTimestamp};
    use billium_documents::{ReadRender, ReadRenderResult, ReadyRender, StoredBlob};
    use billium_ports::{PortFuture, SemanticQuery};

    struct RecordedRender;
    impl SemanticQuery<ReadRender> for RecordedRender {
        type Context = TenantScope;
        type Output = Option<ReadRenderResult>;

        fn execute<'a>(
            &'a self,
            scope: &'a TenantScope,
            query: ReadRender,
        ) -> PortFuture<'a, Self::Output> {
            Box::pin(async move {
                assert_eq!(scope.parts().2, "seller-a");
                let selector = query.selector;
                assert_eq!(selector.template_id, "default");
                assert_eq!(selector.locale, "en-US");
                let ttl = selector.ttl_seconds.map_or(300, DecimalId::get);
                assert!(matches!(ttl, 120 | 300));
                let expires_at = query
                    .at
                    .inner()
                    .checked_add(std::time::Duration::from_secs(u64::try_from(ttl).unwrap()))
                    .unwrap();
                let expires_at: UtcTimestamp = format!("{expires_at:.6}").parse().unwrap();
                let blob_ref = PrefixedUlid::from_parts("blb", 0, 0, 1).unwrap();
                Ok(Some(ReadRenderResult {
                    temporary_url: format!("https://storage.local/read/{blob_ref}"),
                    expires_at,
                    render: ReadyRender {
                        legal_document_ref: selector.document_ref,
                        render_request_ref: PrefixedUlid::from_parts("rnd", 0, 0, 1).unwrap(),
                        render_key_digest: "render-key".into(),
                        blob: StoredBlob {
                            blob_ref,
                            output_digest: "sha256:c5c2e8be6ad0825a56ded1f1a153ceaf11dc060ab44b120a94406a08207babc2".into(),
                            content_type: "application/pdf".into(),
                            byte_size: DecimalId::new(16).unwrap(),
                        },
                    },
                }))
            })
        }
    }

    let (host, signer) = test_host()?;
    let verifier = Ed25519Verifier::new(HashMap::from([(
        "server".into(),
        SigningKey::from_bytes(&[8; 32]).verifying_key(),
    )]));
    let reader: Arc<documents::RenderReader> = Arc::new(RecordedRender);
    let app = ledger_routes(HttpProfile::LedgerOnly)
        .layer(Extension(reader))
        .with_state(Arc::new(host));
    let input: Value = serde_json::from_str(include_str!(
        "../../../../conformance/clients/read-render.json"
    ))?;
    let mut changed = input.clone();
    changed["selector"]["locale"] = json!("ru-RU");
    let tampered = Request::post("/billium/v1/sellers/seller-a/queries")
        .header(header::CONTENT_TYPE, "application/json")
        .header(
            WIRE_SIGNATURE_HEADER,
            sign_json(&signer, &serde_json::to_vec(&input)?)?,
        )
        .body(Body::from(serde_json::to_vec(&changed)?))?;
    let denied = app.clone().oneshot(tampered).await?;
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
    let sig = denied.headers()[WIRE_SIGNATURE_HEADER].to_str()?.to_owned();
    let body = to_bytes(denied.into_body(), BODY_LIMIT).await?;
    let (_, document) = verify_json(&verifier, &sig, &body)?;
    let problem: Value = document.decode()?;
    assert_eq!(problem["code"], "billium.auth.unauthenticated");
    assert!(problem.get("result").is_none());
    let mut defaults = input.clone();
    defaults["selector"] = json!({"legalDocumentRef":input["selector"]["documentRef"]});
    let mut numeric = input.clone();
    numeric["selector"]["ttlSeconds"] = json!(120);
    let path = "/billium/v1/sellers";
    for (seller, input, status) in [
        ("seller-a", input.clone(), 200),
        ("seller-a", defaults, 200),
        ("seller-a", numeric, 200),
        ("another-seller", input, 403),
    ] {
        let input = input.to_string();
        let req = Request::post(format!("{path}/{seller}/queries"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(WIRE_SIGNATURE_HEADER, sign_json(&signer, input.as_bytes())?)
            .body(Body::from(input.clone()))?;
        let result = app.clone().oneshot(req).await?;
        let actual_status = result.status().as_u16();
        assert_eq!(result.headers()[header::CACHE_CONTROL], "no-store");
        let sig = result.headers()[WIRE_SIGNATURE_HEADER].to_str()?.to_owned();
        let bytes = to_bytes(result.into_body(), BODY_LIMIT).await?;
        let (_, doc) = verify_json(&verifier, &sig, &bytes)?;
        let result: Value = doc.decode()?;
        assert_eq!(actual_status, status, "input: {input}; response: {result}");
        if status == 200 {
            assert_eq!(result["schema"], "documents.render.read.v1");
            assert_eq!(
                result["result"]["blobRef"],
                "blb_00000000000000000000000001"
            );
            assert_eq!(
                result["result"]["temporaryUrl"],
                "https://storage.local/read/blb_00000000000000000000000001"
            );
            assert_eq!(result["result"]["byteSize"], "16");
            let _: UtcTimestamp = serde_json::from_value(result["result"]["expiresAt"].clone())?;
        } else {
            assert_eq!(result["code"], "billium.auth.denied");
            assert!(result.get("result").is_none());
        }
    }
    Ok(())
}

#[tokio::test]
async fn liveness_authenticates_the_requested_route_before_checkout() -> Result<(), Box<dyn Error>>
{
    let (host, signer) = test_host()?;
    let signature = sign_json(&signer, br#"{"method":"GET","path":"/billium/live"}"#)?;
    let bindings = ledger_bindings(host.store.clone())?;
    let app = router_with_legacy(host, HttpProfile::LedgerOnly, bindings)?;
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
    let path = "/billium/v1/sellers/seller-a/allocations/reallocate";
    let command = json!({
        "schema":"allocation.reallocate.v1",
        "installationRef":"inst-test","environment":"test","sellerRef":"seller-a",
        "commandKey":"36a2d625-aa39-426d-92d4-0f76e6b36595",
        "paymentRef":"payment-1","policyVersion":"refund/1","mode":"reversal",
    })
    .to_string();
    let signature = sign_json(&signer, command.as_bytes())?;
    for (target, key, expected) in [
        (path.to_owned(), "wrong", 400),
        (path.replace("seller-a", "other"), "wrong", 403),
        (
            path.replace("allocations/reallocate", "payments/execute"),
            "wrong",
            404,
        ),
    ] {
        let request = Request::post(target)
            .header(WIRE_SIGNATURE_HEADER, &signature)
            .header(header::CONTENT_TYPE, "application/json")
            .header("Idempotency-Key", key)
            .body(Body::from(command.clone()))?;
        assert_eq!(
            app.clone().oneshot(request).await?.status().as_u16(),
            expected
        );
    }
    for (header, expected) in [(WIRE_SIGNATURE_HEADER, 401), ("Idempotency-Key", 400)] {
        let value = if header == WIRE_SIGNATURE_HEADER {
            signature.as_str()
        } else {
            "36a2d625-aa39-426d-92d4-0f76e6b36595"
        };
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/json")
            .header(WIRE_SIGNATURE_HEADER, &signature)
            .header("Idempotency-Key", "36a2d625-aa39-426d-92d4-0f76e6b36595")
            .header(header, value)
            .body(Body::from(command.clone()))?;
        assert_eq!(
            app.clone().oneshot(request).await?.status().as_u16(),
            expected
        );
    }
    let incompatible = command.replace("allocation.reallocate.v1", "allocation.reallocate.v9");
    let request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(
            WIRE_SIGNATURE_HEADER,
            sign_json(&signer, incompatible.as_bytes())?,
        )
        .body(Body::from(incompatible))?;
    let response = app.oneshot(request).await?;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let bytes = to_bytes(response.into_body(), BODY_LIMIT).await?;
    let problem: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(problem["code"], "billium.schema.unsupported");
    Ok(())
}

#[tokio::test]
async fn signed_problem_responses_match_the_pinned_catalog() -> Result<(), Box<dyn Error>> {
    let (host, _) = test_host()?;
    let verifier = Ed25519Verifier::new(HashMap::from([(
        "server".into(),
        SigningKey::from_bytes(&[8; 32]).verifying_key(),
    )]));
    let catalog: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../contracts/reference/billium/specs/versions/0.3.0/problem-codes.json"
    ))?;
    let contract: Value = serde_json::from_str(include_str!(
        "../../../../contracts/reference/billium/specs/server/openapi.v1.json"
    ))?;
    assert_eq!(catalog.len(), 31);
    for entry in &catalog {
        let code: ProblemCode = serde_json::from_value(entry["code"].clone())?;
        let expected = if code == ProblemCode::ReferenceUnknown {
            catalog
                .iter()
                .find(|row| row["code"] == "billium.auth.denied")
                .unwrap()
        } else {
            entry
        };
        let response = signed_response(&host, Err(code.into()));
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        let status = response.status().as_u16();
        let signature = response.headers()[WIRE_SIGNATURE_HEADER]
            .to_str()?
            .to_owned();
        let bytes = to_bytes(response.into_body(), BODY_LIMIT).await?;
        let (_, document) = verify_json(&verifier, &signature, &bytes)?;
        let body: Value = document.decode()?;
        for key in ["code", "retryable", "sameKey", "category", "receipt"] {
            assert_eq!(body[key], expected[key], "{code} {key}");
        }
        assert_eq!(body["status"], status);
        assert_eq!(
            contract["x-billium-problem-http"][body["code"].as_str().unwrap()],
            status
        );
    }
    Ok(())
}
