//! Recover a frozen tail through the standalone server as billium_app.
mod http_server;
#[path = "../../billium-store-pg/tests/support/mod.rs"]
mod support;

use billium_store_pg::TenantScope;
use billium_testkit::TestPg19;
use billium_wire::{Ed25519Signer, Ed25519Verifier, WIRE_SIGNATURE_HEADER, sign_json, verify_json};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection};
use std::{
    collections::HashMap,
    error::Error,
    time::{Duration, Instant},
};

#[tokio::test]
async fn frozen_tail_resume_and_reconcile() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, original) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "target", "seller-a", "test")?;
    let mut owner = PgConnection::connect(&pg.admin_url()).await?;
    sqlx::query("INSERT INTO billing_test.billium_financial_session
        (id,tenant_id,installation_ref,epoch,external_owner_session_ref,deployment_generation,external_attachment_generation,authority_epoch,state)
        VALUES ('ses_01J00000000000000000000000',$1,'target',1,'recovery-owner',1,1,1,'recovery')")
        .bind(support::TENANT).execute(&mut owner).await?;
    let start = Instant::now();
    let operator = SigningKey::from_bytes(&[11; 32]);
    let server = SigningKey::from_bytes(&[23; 32]);
    let source = SigningKey::from_bytes(&[19; 32]);
    let config = json!({"listen":"127.0.0.1:0","schema":"billing_test","tenant":support::TENANT,
        "installation":"target","seller":"seller-a","environment":"test","client_kid":"client",
        "client_key":hex::encode(server.verifying_key().as_bytes()),"server_kid":"server",
        "source":"gateway","lineage":"L1","partition":"part-1","owner_session_ref":"owner-1",
        "deployment_generation":1,"attachment_generation":1,"authority_epoch":1,"epoch":1,
        "certificate":"certificate:1","expires_at":"2099-12-01T00:00:00Z","history_import":{
        "source_installation":"inst-test","source_book":"legacy",
        "operator":{"kid":"operator","public_key":hex::encode(operator.verifying_key().as_bytes())},
        "source":{"kid":"source","public_key":hex::encode(source.verifying_key().as_bytes())}}});
    let (original_server, origin) = http_server::start(pg, &config, &server)?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()?;
    let verifier = Ed25519Verifier::new(HashMap::from([("server".into(), server.verifying_key())]));
    let operator = Ed25519Signer::new("operator".into(), operator);
    let source = Ed25519Signer::new("source".into(), source);
    let call = |origin: String, op: Value| {
        let (http, operator, verifier) = (&http, &operator, &verifier);
        async move {
            let input=json!({"schema":"billium.history.operation.v1","sellerRef":"seller-a","environment":"test","installationRef":"target","operation":op}).to_string();
            let response = http
                .post(format!("{origin}/billium/v1/sellers/seller-a/history"))
                .header(
                    WIRE_SIGNATURE_HEADER,
                    sign_json(operator, input.as_bytes())?,
                )
                .header("content-type", "application/json")
                .body(input)
                .send()
                .await?;
            let status = response.status().as_u16();
            let sig = response.headers()[WIRE_SIGNATURE_HEADER]
                .to_str()?
                .to_owned();
            let (_, doc) = verify_json(verifier, &sig, &response.bytes().await?)?;
            Ok::<_, Box<dyn Error>>((status, doc.decode::<Value>()?))
        }
    };
    let mut archive: Value = serde_json::from_str(include_str!(
        "../../../conformance/import/ledger-history.json"
    ))?;
    let golden: Value =
        serde_json::from_str(include_str!("../../../conformance/import/frozen-tail.json"))?;
    archive["tail"]
        .as_array_mut()
        .ok_or("tail")?
        .extend(golden["entries"].as_array().ok_or("entries")?.clone());
    for key in ["throughCursor", "tailChecksum"] {
        archive[key] = golden[key].clone();
    }
    let signed =
        json!({"signature":sign_json(&source,archive.to_string().as_bytes())?,"document":archive});
    let (status, preview) =
        call(origin.clone(), json!({"kind":"preview","archive":signed})).await?;
    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["archiveDigest"], golden["archiveDigest"]);
    let batch = json!({"batchId":"batch-1","archiveDigest":golden["archiveDigest"]});
    let (status, snapshot) = call(
        origin.clone(),
        json!({"kind":"apply","batch":batch,"archive":signed}),
    )
    .await?;
    assert_eq!(status, 200, "{snapshot}");
    let query = json!({"kind":"reconcile","batch":batch});
    assert_ne!(call(origin.clone(), query.clone()).await?.0, 200);
    drop(original_server);
    let mut baseline = original.begin_read(&scope).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM billium_history_archive")
        .fetch_one(baseline.conn())
        .await?;
    assert_eq!(count, 1);
    baseline.commit().await?;
    let backup_started = Instant::now();
    // Use PG 19 client tools against this fixture only. Restore into an empty database.
    let restored = reqwest::Url::parse(&pg.admin_url())?.join("/history_restore")?;
    let backup = std::process::Command::new("docker")
        .args([
            "run",
            "--rm",
            "--network",
            "host",
            "postgres:19.0-trixie",
            "sh",
            "-ec",
            r#"pg_dump -Fc -f /tmp/history.dump "$1"
               psql -X -v ON_ERROR_STOP=1 "$1" -c 'CREATE DATABASE history_restore'
               pg_restore --exit-on-error --single-transaction -d "$2" /tmp/history.dump"#,
            "restore",
            &pg.admin_url(),
            restored.as_str(),
        ])
        .output()?;
    assert!(
        backup.status.success(),
        "{}",
        String::from_utf8_lossy(&backup.stderr)
    );
    pg.restart()?;
    let restore_time = backup_started.elapsed();
    let (_restored_server, origin) = http_server::start_at(restored.as_str(), &config, &server)?;
    let mut app_url = restored;
    app_url
        .set_username("billium_app")
        .map_err(|_| "invalid role")?;
    let pool = sqlx::PgPool::connect(app_url.as_str()).await?;
    let store =
        billium_store_pg::PgStore::new(pool, billium_store_pg::BillingSchema::new("billing_test")?);
    let resume = json!({"kind":"resume","batch":batch});
    let (left, right) = tokio::try_join!(
        call(origin.clone(), resume.clone()),
        call(origin.clone(), resume.clone())
    )?;
    let ((status, first), (other_status, duplicate)) = if left.1["replayed"] == false {
        (left, right)
    } else {
        (right, left)
    };
    assert_eq!(other_status, 200, "{duplicate}");
    assert_eq!(first["replayed"], false);
    assert_eq!(duplicate["replayed"], true);
    assert_eq!(duplicate["receiptId"], first["receiptId"]);
    assert_eq!(status, 200, "{first}");
    assert_eq!(
        first["result"]["body"]["snapshotReceipt"],
        snapshot["receiptId"]
    );
    assert_eq!(first["result"]["body"]["report"], golden["report"]);
    let (status, replay) = call(origin.clone(), resume).await?;
    assert_eq!(status, 200);
    assert_eq!(replay["receiptId"], first["receiptId"]);
    assert_eq!(replay["replayed"], true);
    assert_eq!(
        call(origin.clone(), query).await?,
        (200, golden["report"].clone())
    );
    let mut bad = batch;
    bad["archiveDigest"] = json!("wrong");
    assert_eq!(
        call(origin.clone(), json!({"kind":"resume","batch":bad}))
            .await?
            .0,
        409
    );
    let mut tx = store.begin_read(&scope).await?;
    let counts:(i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM billium_history_row),
        (SELECT count(*) FROM billium_idempotency_receipt),(SELECT count(*) FROM billium_outbox_event)")
        .fetch_one(tx.conn()).await?;
    assert_eq!(counts, (11, 2, 2));
    tx.commit().await?;
    assert!(start.elapsed() - restore_time < Duration::from_secs(5));
    Ok(())
}
