//! S03.02 §2: pull after 10400 and acknowledge 10450 after losing the wakeup.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use billium_api::{AccountingSubscriber, accounting_router};
use billium_core::PrefixedUlid;
use billium_core::scan_json_strict;
use billium_finbridge::FactProjector;
use billium_platform::{FinancialTransaction, JsonObject, OutboxEvent};
use billium_store_pg::{PgStore, TenantScope};
use billium_testkit::TestPg19;
use billium_wire::{Ed25519Signer, Ed25519Verifier, WIRE_SIGNATURE_HEADER, sign_json, verify_json};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};
use tower::ServiceExt;

#[path = "../../billium-finbridge/tests/support/inbox.rs"]
mod inbox;

#[path = "../../billium-store-pg/tests/support/historical_fact.rs"]
mod historical_fact;
#[path = "../../billium-store-pg/tests/support/mod.rs"]
mod support;

async fn seed(store: &PgStore, scope: &TenantScope) -> Result<Vec<u8>, Box<dyn Error>> {
    let vectors: Value = serde_json::from_slice(include_bytes!(
        "../../../plan/materials/schemas/rfc8785-jcs-and-source-fact-ref-vectors.json"
    ))?;
    let vector = vectors["vectors"]
        .as_array()
        .ok_or("missing vector list")?
        .iter()
        .find(|v| v["vectorId"] == "JCS-FINBRIDGE-SOURCE-FACT-REF-009")
        .ok_or("missing vector 009")?;
    let draft = vector["envelopeWithoutRootDigest"].clone();
    historical_fact::seed(store, scope, draft).await
}

fn keypair(seed: u8) -> (Ed25519Signer, Ed25519Verifier) {
    let key = SigningKey::from_bytes(&[seed; 32]);
    let verifier = Ed25519Verifier::new(HashMap::from([("key".into(), key.verifying_key())]));
    (Ed25519Signer::new("key".into(), key), verifier)
}

async fn call(
    app: &Router,
    path: &str,
    context: &Value,
    signer: &Ed25519Signer,
    post: bool,
) -> Result<axum::response::Response, Box<dyn Error>> {
    let input = context.to_string();
    let request = Request::builder()
        .method(if post { "POST" } else { "GET" })
        .uri(path)
        .header("content-type", "application/json")
        .header(WIRE_SIGNATURE_HEADER, sign_json(signer, input.as_bytes())?)
        .body(if post {
            Body::from(input)
        } else {
            Body::empty()
        })?;
    Ok(app.clone().oneshot(request).await?)
}

#[tokio::test]
async fn missed_wakeup_pull_ack_and_archive() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let start = Instant::now();
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(
        support::TENANT,
        "inst_axioma_cloud_ru1",
        "seller_axioma_ooo",
        "test",
    )?;
    let store = store.with_accounting_export(
        scope.clone(),
        JsonObject::encode(&json!({"taxabilityClass":"STANDARD_TAXABLE","priceIncludesVat":true}))?,
    )?;
    let expected = seed(&store, &scope).await?;
    let (client, ingress) = keypair(1);
    let (signer, verify) = keypair(2);
    let service = Arc::new(AccountingSubscriber::new(
        store.clone(),
        scope.clone(),
        "books".into(),
        ingress,
        signer,
    )?);
    let (head, hint, sig) = service.wakeup().await.map_err(|p| p.title)?;
    assert_eq!(head, 10450);
    let hint: Value = verify_json(&verify, &sig, &hint)?.1.decode()?;
    assert_eq!(hint["cursorSeq"], "10450");
    let app = accounting_router(service);
    let context = |schema: &str| json!({"schema":schema,"tenantRef":support::TENANT,"installationRef":"inst_axioma_cloud_ru1","sellerRef":"seller_axioma_ooo","subscriberRef":"books","environment":"test"});
    let request = |path: &str| {
        let mut value = context("billium.accounting.request.v1");
        value["target"] = json!(path);
        value["method"] = json!("GET");
        value
    };
    let get = |path: &str| format!("{path}?afterCursor=10400&limit=100");
    let alias = get("/api/v1/aifina/facts");
    let root = "/billium/v1/sellers/seller_axioma_ooo/accounting";
    let neutral = get(&format!("{root}/facts"));
    let ack_alias = "/api/v1/aifina/cursors/ack";
    let ack_neutral = format!("{root}/cursors/ack");
    let mut ack = context("billium.accounting.ack.v1");
    ack["ackedCursorSeq"] = json!("10450");
    let mut pages = Vec::new();
    for (path, ack_path) in [(&alias, ack_alias), (&neutral, ack_neutral.as_str())] {
        let response = call(&app, path, &request(path), &client, false).await?;
        assert_eq!(response.status(), 200);
        let sig = response.headers()[WIRE_SIGNATURE_HEADER]
            .to_str()?
            .to_owned();
        let body = to_bytes(response.into_body(), 65536).await?;
        let page: Value = verify_json(&verify, &sig, &body)?.1.decode()?;
        assert_eq!(page["throughCursor"], "10450");
        assert_eq!(
            page["facts"][0]["money"],
            json!({"currency":"RUB","amount":"146400.00"})
        );
        assert_eq!(
            scan_json_strict(page["facts"][0].to_string().as_bytes())?.canonical_bytes()?,
            expected
        );
        pages.push(body);
        let receipt = call(&app, ack_path, &ack, &client, true).await?;
        assert_eq!(receipt.status(), 200);
        let sig = receipt.headers()[WIRE_SIGNATURE_HEADER]
            .to_str()?
            .to_owned();
        let body = to_bytes(receipt.into_body(), 65536).await?;
        assert_eq!(
            verify_json(&verify, &sig, &body)?.1.decode::<Value>()?["ackedCursorSeq"],
            "10450"
        );
    }
    assert_eq!(pages[0], pages[1]);
    let path = get(&format!("{root}/facts.jcs.ndjson"));
    let archive = call(&app, &path, &request(&path), &client, false).await?;
    assert_eq!(archive.status(), 200);
    let manifest = URL_SAFE_NO_PAD.decode(archive.headers()["x-billium-manifest"].as_bytes())?;
    let manifest: Value = verify_json(
        &verify,
        archive.headers()[WIRE_SIGNATURE_HEADER].to_str()?,
        &manifest,
    )?
    .1
    .decode()?;
    let bytes = to_bytes(archive.into_body(), 65536).await?;
    assert_eq!(bytes.as_ref(), [expected.as_slice(), b"\n"].concat());
    assert_eq!(
        manifest["sha256"],
        format!("sha256:{:x}", Sha256::digest(&bytes))
    );
    let mut inbox = inbox::Inbox::default();
    let projector = FactProjector::new()?;
    for outcome in ["applied", "noopAlreadyApplied"] {
        for line in bytes
            .strip_suffix(b"\n")
            .ok_or("unfinished archive")?
            .split(|b| *b == b'\n')
        {
            assert_eq!(inbox.ingest(&projector, line)?, outcome);
        }
    }
    assert_eq!(inbox.accepted.len(), 1);
    assert!(inbox.quarantine.is_empty());
    assert_eq!(
        call(&app, &neutral, &request(&alias), &client, false)
            .await?
            .status(),
        401
    );
    let balance = |cursor| {
        format!("{root}/reconciliation/subledger-balance?atCursorSeq={cursor}&currency=RUB")
    };
    let snapshot = |cursor| {
        let path = balance(cursor);
        let signed_context = request(&path);
        let (app, client, verify) = (&app, &client, &verify);
        async move {
            let response = call(app, &path, &signed_context, client, false).await?;
            assert_eq!(response.status(), 200);
            let signature = response.headers()[WIRE_SIGNATURE_HEADER]
                .to_str()?
                .to_owned();
            let bytes = to_bytes(response.into_body(), 65536).await?;
            Ok::<Value, Box<dyn Error>>(verify_json(verify, &signature, &bytes)?.1.decode()?)
        }
    };
    let expected_balance = |cursor: &str, ar: &str, cash: &str, digest: &str| {
        json!({
            "schema":"billium.reconciliation.subledger_balance.v1","atCursorSeq":cursor,"currency":"RUB",
            "openReceivablesMinor":ar,"unappliedCashMinor":cash,"openExposuresMinor":"0","digest":digest
        })
    };
    let zero = expected_balance(
        "0",
        "0",
        "0",
        "sha256:cacac1004bb0f31466790b8c75fbd8add1fa2aa0aede9bd681178952e7365408",
    );
    let invoice = expected_balance(
        "10450",
        "14640000",
        "0",
        "sha256:a683a5354a75397ab81ddda5e2ab13ed5f0589cc14104dd5ba5ab2c4c5b45fd8",
    );
    assert_eq!(snapshot(0).await?, zero);
    assert_eq!(snapshot(10450).await?, invoice);
    let alias = "/api/v1/aifina/reconciliation/account-62?atCursorSeq=10450&currency=RUB";
    let response = call(&app, alias, &request(alias), &client, false).await?;
    assert_eq!(response.status(), 200);
    let sig = response.headers()[WIRE_SIGNATURE_HEADER]
        .to_str()?
        .to_owned();
    let bytes = to_bytes(response.into_body(), 65536).await?;
    assert_eq!(
        verify_json(&verify, &sig, &bytes)?.1.decode::<Value>()?,
        invoice
    );
    let receipt = PrefixedUlid::from_parts("cmd", 0, 0, 2)?;
    let mut tx = store.begin_write(&scope).await?;
    sqlx::query("INSERT INTO billium_idempotency_receipt (id,command_kind,command_key,digest) VALUES ($1,'payment.captured','paid',$2)")
        .bind(receipt.as_str()).bind(format!("sha256:{}", "a".repeat(64))).execute(tx.conn()).await?;
    tx.append_event(&receipt, &OutboxEvent {
        id: PrefixedUlid::from_parts("evt",0,0,2)?,
        topic: "payment.captured.v1".into(),
        occurred_at: "2026-12-01T00:00:00Z".parse()?,
        payload: JsonObject::encode(&json!({"providerAccountRef":"merchant","providerEffectRef":"capture","buyerPartyRef":"buyer",
            "money":{"currency":"RUB","amount":"100000.00"}}))?,
    }).await?;
    tx.commit().await?;
    assert_eq!(
        snapshot(10451).await?,
        expected_balance(
            "10451",
            "14640000",
            "10000000",
            "sha256:8bf94ed8ee6ecc43b8350d08d401adb57071b13f188abb564abcdb0610df537c"
        )
    );
    assert_eq!(snapshot(10450).await?, invoice);
    assert_eq!(snapshot(0).await?, zero);
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}
