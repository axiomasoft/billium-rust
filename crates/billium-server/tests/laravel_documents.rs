//! Composer discovery and legal invoice issuance through the standalone Rust server.
use billium_store_pg::TenantScope;
use billium_testkit::TestPg19;
use ed25519_dalek::SigningKey;
use serde_json::json;
use std::{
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
#[ignore = "install the clean Composer host in conformance/clients/laravel before running"]
async fn clean_laravel_host_issues_document() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "inst-test", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
         VALUES ('mod_01J00000000000000000000002',current_setting('billium.tenant_id'),
                 current_setting('billium.installation_ref'),'documents','accepting',1,1,1)",
    )
    .execute(setup.conn())
    .await?;
    setup.commit().await?;

    let bootstrap = tempfile::tempdir()?;
    std::fs::create_dir(bootstrap.path().join("cache"))?;
    let start = Instant::now();
    let client = SigningKey::from_bytes(&[11; 32]);
    let server = SigningKey::from_bytes(&[23; 32]);
    let config = json!({
        "listen":"127.0.0.1:0","schema":"billing_test","tenant":support::TENANT,
        "installation":"inst-test","seller":"seller-a","environment":"test","client_kid":"client",
        "client_key":hex::encode(client.verifying_key().as_bytes()),"server_kid":"server",
        "source":"embedded-commerz","lineage":"L1","partition":"part-1","owner_session_ref":"owner-1",
        "deployment_generation":1,"attachment_generation":1,"authority_epoch":1,"epoch":1,
        "certificate":"certificate:1","expires_at":"2099-12-01T00:00:00Z",
        "host_operations":{"receivables":true,"documents":true}
    });
    let (first_server, origin) = http_server::start(pg, &config, &server)?;
    let mut php = Command::new("php");
    php.arg(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../conformance/clients/laravel/issue-invoice.php"
    ))
    .arg(bootstrap.path())
    .env("BILLIUM_ORIGIN", origin)
    .env("BILLIUM_CLIENT_KID", "client")
    .env("BILLIUM_CLIENT_SEED", hex::encode(client.to_bytes()))
    .env("BILLIUM_SERVER_KID", "server")
    .env(
        "BILLIUM_SERVER_PUBLIC_KEY",
        hex::encode(server.verifying_key().as_bytes()),
    )
    .env("BILLIUM_INSTALLATION_REF", "inst-test")
    .env("BILLIUM_ENVIRONMENT", "test")
    .env("BILLIUM_SELLER_REF", "seller-a");
    let committed = php.env("BILLIUM_DROP_RESPONSE", "1").output()?;
    assert!(
        committed.status.success(),
        "{}",
        String::from_utf8_lossy(&committed.stderr)
    );
    assert!(!committed.stdout.is_empty());
    drop(first_server);
    let restart_started = Instant::now();
    pg.restart()?;
    let restart_time = restart_started.elapsed();
    let (_successor, origin) = http_server::start(pg, &config, &server)?;
    php.env_remove("BILLIUM_DROP_RESPONSE")
        .arg("replay")
        .env("BILLIUM_ORIGIN", origin)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let left = php.spawn()?;
    let right = php.spawn()?;
    for child in [left, right] {
        let retry = child.wait_with_output()?;
        assert!(
            retry.status.success(),
            "{}",
            String::from_utf8_lossy(&retry.stderr)
        );
        assert_eq!(retry.stdout, committed.stdout);
    }
    let elapsed = start.elapsed() - restart_time;
    println!("Laravel document smoke completed in {elapsed:.3?} after fixture setup");
    assert!(
        elapsed < Duration::from_secs(5),
        "smoke ran for {elapsed:?}"
    );
    Ok(())
}
