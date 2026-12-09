//! Profile and lifecycle smoke through the production server binary.

use billium_store_pg::TenantScope;
use billium_testkit::TestPg19;
use billium_wire::{Ed25519Signer, WIRE_SIGNATURE_HEADER, sign_json};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use std::{
    error::Error,
    process::Command,
    time::{Duration, Instant},
};

#[path = "../../billium-store-pg/tests/support/active_session.rs"]
mod active_session;
mod http_server;
#[path = "../../billium-store-pg/tests/support/mod.rs"]
mod support;

fn config(client: &SigningKey) -> Value {
    json!({
        "listen":"127.0.0.1:0","profile":"ledger-only","schema":"billing_test","tenant":support::TENANT,
        "installation":"inst-test","seller":"seller-a","environment":"test","client_kid":"client",
        "client_key":hex::encode(client.verifying_key().as_bytes()),"server_kid":"server",
        "source":"embedded-commerz","lineage":"L1","partition":"part-1","owner_session_ref":"owner-1",
        "deployment_generation":1,"attachment_generation":1,"authority_epoch":1,"epoch":1,
        "certificate":"certificate:1","expires_at":"2099-12-01T00:00:00Z"
    })
}

fn check_config(config: &Value) -> Result<std::process::Output, Box<dyn Error>> {
    let file = tempfile::NamedTempFile::new()?;
    std::fs::write(file.path(), config.to_string())?;
    Ok(Command::new(env!("CARGO_BIN_EXE_billium-server"))
        .arg("--check-config")
        .env("BILLIUM_HOST_CONFIG", file.path())
        .output()?)
}

#[test]
fn binary_selects_only_configured_components() -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    let mut config = config(&SigningKey::from_bytes(&[11; 32]));
    let minimal = check_config(&config)?;
    assert!(minimal.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&minimal.stdout)?,
        json!({
            "profile":"ledger-only","modules":["platform","ledger"],
            "accounting_export":false,"history_import":false,
            "accounting_wakeup":false,"otlp_metrics":false,"outgoing_payments":false
        })
    );
    config["profile"] = json!("standalone-billium");
    assert!(!check_config(&config)?.status.success());
    config["profile"] = json!("remote-billium");
    let remote = check_config(&config)?;
    assert_eq!(remote.status.success(), cfg!(feature = "remote"));
    if remote.status.success() {
        let selection: Value = serde_json::from_slice(&remote.stdout)?;
        assert_eq!(selection["outgoing_payments"], false);
        assert_eq!(selection["otlp_metrics"], false);
        assert_eq!(selection["accounting_wakeup"], false);
    }
    config["outgoing_payments"] = json!(true);
    assert!(!check_config(&config)?.status.success());
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}

#[tokio::test]
async fn binary_reports_readiness_and_drains() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "inst-test", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let start = Instant::now();
    let client = SigningKey::from_bytes(&[11; 32]);
    let server_key = SigningKey::from_bytes(&[23; 32]);
    let mut config = config(&client);
    let signer = Ed25519Signer::new("client".into(), client);
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()?;
    let (mut server, origin) = http_server::start(pg, &config, &server_key)?;
    let ready = http.get(format!("{origin}/health/ready")).send().await?;
    assert_eq!(ready.status(), 200);
    assert_eq!(
        ready.headers()["x-billium-readiness"],
        "billium.server.readiness"
    );
    let path = "/billium/ready";
    let signature = sign_json(
        &signer,
        json!({"method":"GET","path":path}).to_string().as_bytes(),
    )?;
    assert_eq!(
        http.get(format!("{origin}{path}")).send().await?.status(),
        401
    );
    assert_eq!(
        http.get(format!("{origin}{path}"))
            .header(WIRE_SIGNATURE_HEADER, &signature)
            .send()
            .await?
            .status(),
        200
    );
    #[cfg(unix)]
    {
        assert!(
            Command::new("kill")
                .args(["-TERM", &server.0.id().to_string()])
                .status()?
                .success()
        );
        let status = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Some(status) = server.0.try_wait()? {
                    return Ok::<_, std::io::Error>(status);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await??;
        assert!(status.success());
    }
    #[cfg(not(unix))]
    drop(server);
    if cfg!(feature = "remote") {
        config["profile"] = json!("remote-billium");
        config["accounting_tax_context"] = json!({"taxabilityClass":"out_of_scope"});
        let collector = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        config["otlp_metrics"] =
            json!({"endpoint":format!("http://{}/v1/metrics", collector.local_addr()?)});
        let (metrics, mut reports) = tokio::sync::mpsc::channel(1);
        let collector = tokio::spawn(async move {
            let router = axum::Router::new().route(
                "/v1/metrics",
                axum::routing::post(move |body: String| async move {
                    let _ = metrics.try_send(body);
                    axum::http::StatusCode::OK
                }),
            );
            axum::serve(collector, router).await
        });
        let (_remote, origin) = http_server::start(pg, &config, &server_key)?;
        assert_eq!(
            http.get(format!("{origin}/health/live"))
                .send()
                .await?
                .status(),
            200
        );
        let ready = http.get(format!("{origin}/health/ready")).send().await?;
        assert_eq!(ready.status(), 503);
        assert_eq!(
            ready.headers()["x-billium-readiness"],
            "billium.server.outgoing_disabled"
        );
        assert_eq!(
            http.get(format!("{origin}{path}"))
                .header(WIRE_SIGNATURE_HEADER, &signature)
                .send()
                .await?
                .status(),
            503
        );
        for route in ["observations", "payments/execute", "receivable-commands"] {
            assert_eq!(
                http.post(format!("{origin}/billium/v1/sellers/seller-a/{route}"))
                    .send()
                    .await?
                    .status(),
                404
            );
        }
        let report = tokio::time::timeout(Duration::from_secs(2), reports.recv())
            .await?
            .ok_or("missing OTLP report")?;
        collector.abort();
        let body: Value = serde_json::from_str(&report)?;
        let gauges = body["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .ok_or("missing gauges")?;
        assert_eq!(gauges.len(), 5);
        assert_eq!(gauges[0]["name"], "billium_outbox_lag_seconds");
        assert_eq!(gauges[3]["name"], "billium_execution_unknown");
        assert!(
            gauges
                .iter()
                .all(|metric| metric["gauge"]["dataPoints"][0]["asInt"] == "0")
        );
    }
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}
