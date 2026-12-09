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
    let (_server, origin) = http_server::start(pg, &config, &server)?;
    let result = Command::new("php")
        .arg(concat!(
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
        .env("BILLIUM_SELLER_REF", "seller-a")
        .output()?;
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success()
            && stdout
                .lines()
                .any(|line| line == "Laravel document smoke passed"),
        "Laravel document smoke failed ({}):\n{stdout}\n{}",
        result.status,
        String::from_utf8_lossy(&result.stderr),
    );
    let elapsed = start.elapsed();
    println!("Laravel document smoke completed in {elapsed:.3?} after fixture setup");
    assert!(
        elapsed < Duration::from_secs(5),
        "smoke ran for {elapsed:?}"
    );
    Ok(())
}
