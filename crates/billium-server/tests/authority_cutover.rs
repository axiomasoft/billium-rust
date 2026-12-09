//! MGATE-01 and MGATE-05 through the production operator CLI and signed billing HTTP.

#[path = "../../billium-store-pg/tests/support/active_session.rs"]
mod active_session;
mod http_server;
#[path = "../../billium-store-pg/tests/support/mod.rs"]
mod support;

use billium_core::scan_json_strict;
use billium_store_pg::TenantScope;
use billium_testkit::TestPg19;
use billium_wire::{Ed25519Signer, Ed25519Verifier, WIRE_SIGNATURE_HEADER, sign_json, verify_json};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, PgConnection, SqlSafeStr};
use std::{
    collections::HashMap,
    error::Error,
    process::{Command, Output},
    time::{Duration, Instant},
};

fn signed(signer: &Ed25519Signer, document: Value) -> Result<Value, Box<dyn Error>> {
    Ok(
        json!({"signature":sign_json(signer, document.to_string().as_bytes())?, "document":document}),
    )
}

fn operator(config: &Value, url: &reqwest::Url, packet: &Value) -> Result<Output, Box<dyn Error>> {
    let settings = tempfile::NamedTempFile::new()?;
    let input = tempfile::NamedTempFile::new()?;
    std::fs::write(settings.path(), config.to_string())?;
    std::fs::write(input.path(), packet.to_string())?;
    Ok(Command::new(env!("CARGO_BIN_EXE_billium-server"))
        .args(["--authority-cutover"])
        .arg(input.path())
        .env("BILLIUM_CUTOVER_CONFIG", settings.path())
        .env("BILLIUM_CUTOVER_DATABASE_URL", url.as_str())
        .output()?)
}

fn succeeded(output: Output) -> Result<Value, Box<dyn Error>> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

async fn record_obligation(
    http: &reqwest::Client,
    origin: &str,
    signer: &Ed25519Signer,
    verifier: &Ed25519Verifier,
    command_key: &str,
) -> Result<(u16, Value), Box<dyn Error>> {
    let obligation_ref = match command_key {
        "obligation-before" => "obl_01J00000000000000000000001",
        "obligation-after" => "obl_01J00000000000000000000002",
        _ => "obl_01J00000000000000000000003",
    };
    let input = json!({
        "schema":"ledger.receivable.command.v1","sellerRef":"seller-a","environment":"test","installationRef":"inst-test",
        "commandKey":command_key,"command":{"operation":"recordObligation","input":{
            "billingAccountRef":"account-1","obligationRef":obligation_ref,"basisRef":command_key,
            "customerRef":"buyer-1","componentRef":"item",
            "termsDigest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "money":{"minor":"12000","currency":"RUB"}
        }}
    }).to_string();
    let response = http
        .post(format!(
            "{origin}/billium/v1/sellers/seller-a/receivable-commands"
        ))
        .header("content-type", "application/json")
        .header("Idempotency-Key", command_key)
        .header(WIRE_SIGNATURE_HEADER, sign_json(signer, input.as_bytes())?)
        .body(input)
        .send()
        .await?;
    let status = response.status().as_u16();
    let signature = response.headers()[WIRE_SIGNATURE_HEADER]
        .to_str()?
        .to_owned();
    let (_, body) = verify_json(verifier, &signature, &response.bytes().await?)?;
    Ok((status, body.decode()?))
}

#[tokio::test]
async fn sealed_writer_cannot_commit_and_successor_replays_original_receipt()
-> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "inst-test", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let mut owner = PgConnection::connect(&pg.admin_url()).await?;
    sqlx::query("CREATE ROLE billium_cutover LOGIN PASSWORD 'fixture' NOSUPERUSER NOBYPASSRLS")
        .execute(&mut owner)
        .await?;
    let grants = include_str!("../../../deploy/authority-cutover-grants.sql")
        .replace(":\"schema\"", "\"billing_test\"");
    sqlx::raw_sql(AssertSqlSafe(grants).into_sql_str())
        .execute(&mut owner)
        .await?;
    let mut url = reqwest::Url::parse(&pg.admin_url())?;
    url.set_username("billium_cutover")
        .map_err(|_| "invalid control URL")?;

    let start = Instant::now();
    let client = SigningKey::from_bytes(&[11; 32]);
    let server = SigningKey::from_bytes(&[23; 32]);
    let source = SigningKey::from_bytes(&[19; 32]);
    let authority = SigningKey::from_bytes(&[37; 32]);
    let cutover_scope = json!({"tenant":support::TENANT,"installation":"inst-test","seller":"seller-a","environment":"test"});
    let settings = json!({"schema":"billing_test","scope":cutover_scope,
        "source_kid":"source","source_key":hex::encode(source.verifying_key().as_bytes()),
        "authority_kid":"authority","authority_key":hex::encode(authority.verifying_key().as_bytes())});
    let mut config = json!({"listen":"127.0.0.1:0","schema":"billing_test","tenant":support::TENANT,
        "installation":"inst-test","seller":"seller-a","environment":"test","client_kid":"client",
        "client_key":hex::encode(client.verifying_key().as_bytes()),"server_kid":"server",
        "source":"embedded-commerz","lineage":"L1","partition":"part-1","owner_session_ref":"owner-1",
        "deployment_generation":1,"attachment_generation":1,"authority_epoch":1,"epoch":1,
        "certificate":"certificate:1","expires_at":"2099-12-01T00:00:00Z",
        "host_operations":{"receivables":true}});
    let (_old, old_origin) = http_server::start(pg, &config, &server)?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()?;
    let verifier = Ed25519Verifier::new(HashMap::from([("server".into(), server.verifying_key())]));
    let client = Ed25519Signer::new("client".into(), client);
    let source = Ed25519Signer::new("source".into(), source);
    let authority = Ed25519Signer::new("authority".into(), authority);
    let (status, previous) =
        record_obligation(&http, &old_origin, &client, &verifier, "obligation-before").await?;
    assert_eq!(status, 200, "{previous}");
    assert_eq!(previous["replayed"], false);

    let plan = json!({"schema":"billium.authority.cutover.v1","scope":cutover_scope,
        "evidenceDigest":scan_json_strict(include_bytes!("../../../conformance/import/frozen-tail.json"))?.envelope_digest("")?,
        "source":{"id":"ses_01J00000000000000000000000","ownerSessionRef":"owner-1",
            "deploymentGeneration":"1","attachmentGeneration":"1","authorityEpoch":"1","epoch":"1"},
        "target":{"id":"ses_01J00000000000000000000001","ownerSessionRef":"owner-2",
            "deploymentGeneration":"2","attachmentGeneration":"1","authorityEpoch":"2","epoch":"2"}});
    let plan_digest = scan_json_strict(plan.to_string().as_bytes())?.envelope_digest("")?;
    let proof =
        |kind| json!({"kind":kind,"planDigest":plan_digest,"expiresAt":"2099-12-01T00:00:00Z"});
    let seal = json!({"plan":plan,"freeze":signed(&source, proof("sourceFreezeCertificate"))?});
    let mut activate = seal.clone();
    activate["activation"] = json!({
        "retirement":signed(&source, proof("retirementProof"))?,
        "certificate":signed(&authority, proof("activationCertificate"))?
    });
    for (field, foreign) in [
        ("seller", "seller-b"),
        ("environment", "live"),
        ("installation", "inst-other"),
        ("tenant", "ten_01J00000000000000000000001"),
    ] {
        let mut settings = settings.clone();
        settings["scope"][field] = json!(foreign);
        assert!(
            !operator(&settings, &url, &seal)?.status.success(),
            "{field}"
        );
    }
    assert!(!operator(&settings, &url, &activate)?.status.success());
    // Hold the same session-row lock an admitted billing root retains until commit.
    let drain_started = Instant::now();
    let mut root = store.begin_write(&scope).await?;
    let epoch: i64 = sqlx::query_scalar("SELECT epoch FROM billium_financial_session FOR SHARE")
        .fetch_one(root.conn())
        .await?;
    assert_eq!(epoch, 1);
    let mut expiring_proof = proof("sourceFreezeCertificate");
    let expires: String = sqlx::query_scalar(
        r#"SELECT to_char(clock_timestamp() + interval '2 seconds','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')"#
    ).fetch_one(&mut owner).await?;
    expiring_proof["expiresAt"] = json!(expires);
    let expiring = json!({"plan":plan,"freeze":signed(&source, expiring_proof)?});
    let (control, database) = (settings.clone(), url.clone());
    let waiting = tokio::task::spawn_blocking(move || {
        operator(&control, &database, &expiring).map_err(|e| e.to_string())
    });
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM pg_stat_activity WHERE usename='billium_cutover'
                  AND wait_event_type='Lock' AND cardinality(pg_blocking_pids(pid))>0)",
            )
            .fetch_one(&mut owner)
            .await?;
            if blocked {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, sqlx::Error>(())
    })
    .await??;
    sqlx::query("SELECT pg_sleep(greatest(0,extract(epoch FROM ($1::text::timestamptz-clock_timestamp()))))")
        .bind(&expires).execute(&mut owner).await?;
    root.commit().await?;
    assert!(!waiting.await??.status.success());
    let drain_time = drain_started.elapsed();
    let sealed = succeeded(operator(&settings, &url, &seal)?)?;
    assert_eq!(sealed["phase"], "seal");
    assert_eq!(sealed["planDigest"], plan_digest);
    let (status, problem) =
        record_obligation(&http, &old_origin, &client, &verifier, "obligation-after").await?;
    assert_eq!(
        (status, &problem["code"]),
        (423, &json!("billium.recovery.required"))
    );
    let restart_started = Instant::now();
    pg.restart()?;
    let restart_time = restart_started.elapsed();
    let mut renewed = activate.clone();
    let mut newer = proof("sourceFreezeCertificate");
    newer["expiresAt"] = json!("2099-12-02T00:00:00Z");
    renewed["freeze"] = signed(&source, newer)?;
    assert!(!operator(&settings, &url, &renewed)?.status.success());
    let (active, competing) = std::thread::scope(|threads| {
        let other = threads.spawn(|| operator(&settings, &url, &activate).unwrap());
        (operator(&settings, &url, &activate), other.join().unwrap())
    });
    let active = succeeded(active?)?;
    assert_eq!(succeeded(competing)?, active);
    assert_eq!(active["freezeDigest"], sealed["freezeDigest"]);
    assert_eq!(succeeded(operator(&settings, &url, &activate)?)?, active);

    config["owner_session_ref"] = json!("owner-2");
    config["deployment_generation"] = json!(2);
    config["authority_epoch"] = json!(2);
    config["epoch"] = json!(2);
    config["certificate"] = active["certificateDigest"].clone();
    let (_new, new_origin) = http_server::start(pg, &config, &server)?;
    let (status, replay) =
        record_obligation(&http, &new_origin, &client, &verifier, "obligation-before").await?;
    assert_eq!(status, 200, "{replay}");
    assert_eq!(replay["replayed"], true);
    for field in ["receiptRef", "receiptClass", "result"] {
        assert_eq!(replay[field], previous[field]);
    }
    let (status, next) =
        record_obligation(&http, &new_origin, &client, &verifier, "obligation-after").await?;
    assert_eq!(status, 200, "{next}");
    assert_eq!(next["replayed"], false);
    assert_ne!(next["receiptRef"], previous["receiptRef"]);
    assert_eq!(
        record_obligation(&http, &old_origin, &client, &verifier, "stale")
            .await?
            .0,
        423
    );

    // Roll forward after the successor's write. Keep both receipts available.
    let mut forward = plan.clone();
    forward["source"] = plan["target"].clone();
    forward["target"] = json!({"id":"ses_01J00000000000000000000002","ownerSessionRef":"owner-3",
        "deploymentGeneration":"3","attachmentGeneration":"2","authorityEpoch":"3","epoch":"3"});
    let digest = scan_json_strict(forward.to_string().as_bytes())?.envelope_digest("")?;
    let forward_proof =
        |kind| json!({"kind":kind,"planDigest":digest,"expiresAt":"2099-12-01T00:00:00Z"});
    let mut packet =
        json!({"plan":forward,"freeze":signed(&source,forward_proof("sourceFreezeCertificate"))?});
    succeeded(operator(&settings, &url, &packet)?)?;
    assert_eq!(
        record_obligation(&http, &new_origin, &client, &verifier, "stale-next")
            .await?
            .0,
        423
    );
    packet["activation"] = json!({"retirement":signed(&source,forward_proof("retirementProof"))?,
        "certificate":signed(&authority,forward_proof("activationCertificate"))?});
    let forward_receipt = succeeded(operator(&settings, &url, &packet)?)?;
    for field in ["deployment_generation", "authority_epoch", "epoch"] {
        config[field] = json!(3);
    }
    config["attachment_generation"] = json!(2);
    config["owner_session_ref"] = json!("owner-3");
    config["certificate"] = forward_receipt["certificateDigest"].clone();
    let (_forward, origin) = http_server::start(pg, &config, &server)?;
    for (key, original) in [
        ("obligation-before", &previous),
        ("obligation-after", &next),
    ] {
        let (status, receipt) = record_obligation(&http, &origin, &client, &verifier, key).await?;
        assert_eq!(status, 200);
        assert_eq!(receipt["replayed"], true);
        assert_eq!(receipt["receiptRef"], original["receiptRef"]);
    }
    let (status, third) =
        record_obligation(&http, &origin, &client, &verifier, "roll-forward").await?;
    assert_eq!(status, 200, "{third}");
    assert_eq!(third["replayed"], false);
    let mut read = store.begin_read(&scope).await?;
    let epochs: Vec<i64> =
        sqlx::query_scalar("SELECT session_epoch FROM billium_money_commit_log ORDER BY commit_no")
            .fetch_all(read.conn())
            .await?;
    assert_eq!(epochs, [1, 2, 3]);
    let balances: Vec<(i64, String)> = sqlx::query_as(
        "SELECT amount_due_minor, currency FROM billium_obligation ORDER BY obligation_ref",
    )
    .fetch_all(read.conn())
    .await?;
    assert_eq!(
        balances,
        [
            (12_000, "RUB".into()),
            (12_000, "RUB".into()),
            (12_000, "RUB".into())
        ]
    );
    read.commit().await?;
    let elapsed = start.elapsed() - restart_time - drain_time;
    assert!(elapsed < Duration::from_secs(5), "smoke took {elapsed:?}");
    println!(
        "{}",
        json!({
            "scenario":"P8.3 local PG 19 rehearsal",
            "scope":cutover_scope,"seal":sealed,"activation":active,
            "previous":previous,"replay":replay,"next":next,"commitEpochs":["1","2","3"],"rollForward":forward_receipt,
            "staleWriterStatus":423,"measuredMilliseconds":elapsed.as_millis().to_string()
        })
    );
    Ok(())
}
