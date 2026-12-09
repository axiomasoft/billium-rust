//! | Donor Billium a3910f4 | Ledger-only HTTP parity |
//! |---|---|
//! | HTTP-21, BC-ENV-21 apply-gap-parked-then-drained (first delivery) | Signed source intake, confirmed RUB totals and stored receipt recovery through the standalone binary. |
use billium_core::scan_json_strict;
use billium_store_pg::TenantScope;
use billium_testkit::TestPg19;
use billium_wire::{Ed25519Signer, Ed25519Verifier, WIRE_SIGNATURE_HEADER, sign_json, verify_json};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    error::Error,
    process::Command,
    time::{Duration, Instant},
};
#[path = "../../billium-store-pg/tests/support/active_session.rs"]
mod active_session;
#[path = "../../billium-store-pg/tests/support/mod.rs"]
mod support;

mod http_server;

#[tokio::test]
async fn signed_observation_status_and_recovery() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "inst-test", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
         VALUES ('mod_01J00000000000000000000002',current_setting('billium.tenant_id'),
                 current_setting('billium.installation_ref'),'rating','accepting',1,1,1)",
    ).execute(setup.conn()).await?;
    setup.commit().await?;
    let start = Instant::now();
    let client_key = SigningKey::from_bytes(&[11; 32]);
    let server_key = SigningKey::from_bytes(&[23; 32]);
    let config = json!({"listen":"127.0.0.1:0","schema":"billing_test","tenant":support::TENANT,
        "installation":"inst-test","seller":"seller-a","environment":"test","client_kid":"client",
        "client_key":hex::encode(client_key.verifying_key().as_bytes()),"server_kid":"server",
        "source":"embedded-commerz","lineage":"L1","partition":"part-1","owner_session_ref":"owner-1",
        "deployment_generation":1,"attachment_generation":1,"authority_epoch":1,"epoch":1,
        "certificate":"certificate:1","expires_at":"2099-12-01T00:00:00Z",
        "host_operations":{"commercial":true}});
    let (_server, origin) = http_server::start(pg, &config, &server_key)?;
    if std::env::var("BILLIUM_LEDGER_SMOKE_CLIENT").as_deref() == Ok("laravel") {
        let smoke = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bridges/billium-laravel/tests/smoke.php"
        );
        let observation = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../billium-store-pg/tests/fixtures/apply-gap-parked-then-drained.jsonl"
        );
        let mut php = Command::new("php");
        php.arg(smoke)
            .arg(observation)
            .env("BILLIUM_ORIGIN", &origin)
            .env("BILLIUM_CLIENT_KID", "client")
            .env("BILLIUM_CLIENT_SEED", hex::encode(client_key.to_bytes()))
            .env("BILLIUM_SERVER_KID", "server")
            .env(
                "BILLIUM_SERVER_PUBLIC_KEY",
                hex::encode(server_key.verifying_key().as_bytes()),
            )
            .env("BILLIUM_INSTALLATION_REF", "inst-test")
            .env("BILLIUM_ENVIRONMENT", "test")
            .env("BILLIUM_SELLER_REF", "seller-a");
        let lost = php.env("BILLIUM_DROP_RESPONSE", "1").output()?;
        assert!(
            lost.status.success(),
            "{}",
            String::from_utf8_lossy(&lost.stderr)
        );
        assert_eq!(
            String::from_utf8(lost.stdout)?.trim(),
            "observation:embedded-commerz:op-1#1"
        );
        php.env_remove("BILLIUM_DROP_RESPONSE");
        let restart_started = Instant::now();
        pg.restart()?;
        let restart_time = restart_started.elapsed();
        php.arg("recover");
        let mut first = php.spawn()?;
        let mut second = php.spawn()?;
        assert!(first.wait()?.success());
        assert!(second.wait()?.success());
        assert!(start.elapsed() - restart_time < Duration::from_secs(5));
        return Ok(());
    }
    let signer = Ed25519Signer::new("client".into(), client_key);
    let verifier = Ed25519Verifier::new(HashMap::from([(
        "server".into(),
        server_key.verifying_key(),
    )]));
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()?;
    let call = |path: String, body: Option<Value>| {
        let (http, signer, verifier, origin) = (&http, &signer, &verifier, &origin);
        async move {
            let input = body
                .clone()
                .unwrap_or_else(|| json!({"method":"GET","path":path}))
                .to_string();
            let url = format!("{origin}{path}");
            let request = if body.is_some() {
                http.post(url)
                    .header("content-type", "application/json")
                    .body(input.clone())
            } else {
                http.get(url)
            };
            let response = request
                .header(WIRE_SIGNATURE_HEADER, sign_json(signer, input.as_bytes())?)
                .send()
                .await?;
            let status = response.status();
            let sig = response.headers()[WIRE_SIGNATURE_HEADER]
                .to_str()?
                .to_owned();
            let bytes = response.bytes().await?;
            let (_, doc) = verify_json(verifier, &sig, &bytes)?;
            assert_eq!(doc.canonical_bytes()?.as_slice(), bytes.as_ref());
            let v: Value = doc.decode()?;
            if let Some(digest) = v.get("digest") {
                assert_eq!(
                    digest,
                    &scan_json_strict(&bytes)?.envelope_digest("digest")?
                );
            }
            Ok::<_, Box<dyn Error>>((status.as_u16(), v))
        }
    };
    let (status, caps) = call("/billium/v1/capabilities".into(), None).await?;
    assert_eq!((status, &caps["features"]["receipt"]), (200, &json!(true)));
    let observation: Value = serde_json::from_str(
        include_str!("../../billium-store-pg/tests/fixtures/apply-gap-parked-then-drained.jsonl")
            .lines()
            .next()
            .ok_or("missing fixture")?,
    )?;
    let path = |action: &str| format!("/billium/v1/sellers/seller-a/{action}");
    let (denied, problem) = call(
        path("observations").replace("seller-a", "seller-b"),
        Some(observation.clone()),
    )
    .await?;
    assert_eq!(
        (denied, &problem["code"]),
        (403, &json!("billium.auth.denied"))
    );
    let (status, receipt) = call(path("observations"), Some(observation)).await?;
    assert_eq!(status, 200, "{receipt}");
    let reference = "observation:embedded-commerz:op-1#1";
    assert_eq!(receipt["receiptRef"], reference);
    assert_eq!(receipt["replayed"], false);
    let request = |schema: &str| json!({"schema":schema,"sellerRef":"seller-a","environment":"test","installationRef":"inst-test"});
    let mut q = request("billium.query.v1");
    q["query"] = json!("paymentStatus");
    q["selector"] = json!({"paymentRef":"op-1"});
    let (status, projection) = call(path("queries"), Some(q)).await?;
    assert_eq!(status, 200, "{projection}");
    let applied = &projection["result"]["applied"];
    for (field, amount) in [
        ("requested", "100.00"),
        ("authorizedTotal", "100.00"),
        ("capturedTotal", "10.00"),
        ("refundedTotal", "0.00"),
    ] {
        assert_eq!(applied[field], json!({"currency":"RUB","amount":amount}));
    }
    let mut q = request("receipt.find.v1");
    q["receiptRef"] = json!(reference);
    let (status, found) = call(path("receipts/find"), Some(q)).await?;
    assert_eq!(status, 200);
    assert_eq!(found["body"], receipt);
    let mut reallocate = request("allocation.reallocate.v1");
    reallocate["commandKey"] = json!("36a2d625-aa39-426d-92d4-0f76e6b36595");
    reallocate["policyVersion"] = json!("refund/1");
    reallocate["mode"] = json!("reversal");
    for (payment, status, code) in [
        ("foreign-or-absent", 403, "billium.auth.denied"),
        ("op-1", 400, "billium.validation.invalid"),
    ] {
        reallocate["paymentRef"] = json!(payment);
        let (actual, problem) =
            call(path("allocations/reallocate"), Some(reallocate.clone())).await?;
        assert_eq!((actual, &problem["code"]), (status, &json!(code)));
    }
    // PHP a3910f4 PricingStrategyTest: a 49.00 USD fixed price yields 4900 minor units.
    let mut publish = request("commercial.command.v1");
    publish["commandKey"] = json!("fixed-price-smoke");
    publish["command"] = json!({"operation":"publishPrice","input":{
        "sellerRef":"seller-a", "key":{"priceRef":"fixed-smoke","version":"1"},
        "strategyVersion":1, "currency":"USD", "currencyExponent":2,
        "exponentVersion":"ISO4217-2026-10", "unit":"call",
        "quantityRules":{"scale":3,"conversionNumerator":"1","conversionDenominator":"1",
            "billingIncrement":"1","incrementMode":"none"},
        "terms":{"strategyId":"fixed","amount":"49.00"},
        "roundingMode":"HALF_UP","roundingPolicyVersion":"v1"
    }});
    let (status, denied) = call(
        path("commercial-commands").replace("seller-a", "seller-b"),
        Some(publish.clone()),
    )
    .await?;
    assert_eq!(
        (status, &denied["code"]),
        (403, &json!("billium.auth.denied"))
    );
    let (status, published) = call(path("commercial-commands"), Some(publish.clone())).await?;
    assert_eq!(status, 200, "{published}");
    assert_eq!(published["replayed"], false);
    let restart_started = Instant::now();
    pg.restart()?;
    let restart_time = restart_started.elapsed();
    let ((status, replayed), (second_status, second)) = tokio::try_join!(
        call(path("commercial-commands"), Some(publish.clone())),
        call(path("commercial-commands"), Some(publish))
    )?;
    assert_eq!(second_status, 200);
    assert_eq!(second, replayed);
    assert_eq!(status, 200, "{replayed}");
    assert_eq!(replayed["replayed"], true);
    assert_eq!(replayed["receiptRef"], published["receiptRef"]);
    let mut quote = request("commercial.query.v1");
    quote["query"] = json!({"operation":"quotePrice","input":{"key":{"priceRef":"fixed-smoke","version":"1"},"input":{}}});
    let (status, quoted) = call(path("commercial-queries"), Some(quote)).await?;
    assert_eq!(status, 200, "{quoted}");
    assert_eq!(
        quoted["result"]["subtotal"],
        json!({"currency":"USD","minor":"4900"})
    );
    assert!(start.elapsed() - restart_time < Duration::from_secs(5));
    Ok(())
}
