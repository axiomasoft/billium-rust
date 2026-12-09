//! Signed legacy snapshot through the production recovery command and read ports.
mod support;

use billium_core::{PrefixedUlid, ProblemCode};
use billium_import::{
    ApplyHistory, HistoryExport, HistoryKey, PreviewHistory, SignedArchive, seal_archive,
};
use billium_platform::ReceiptResult;
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{PgHistory, TenantScope};
use billium_testkit::TestPg19;
use billium_wire::{Ed25519Signer, Ed25519Verifier};
use ed25519_dalek::SigningKey;
use sqlx::{Connection, PgConnection};
use std::{
    collections::HashMap,
    error::Error,
    time::{Duration, Instant},
};

const ARCHIVE: &[u8] = include_bytes!("../../../conformance/import/ledger-history.json");
const DIGEST: &str = "sha256:9025b187d506c14be6bf10e6d01146b7499a1187c0eb6a4e5023b69b652c6c4d";

fn command(n: u64, archive: SignedArchive) -> Result<ApplyHistory, Box<dyn Error>> {
    Ok(ApplyHistory {
        id: PrefixedUlid::from_parts("cmd", 0, 0, n)?,
        received_at: "2026-10-16T00:00:00Z".parse()?,
        expected_digest: DIGEST.into(),
        archive,
    })
}

#[tokio::test]
async fn import_and_replay_one_recovery_scope() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "target", "seller-a", "test")?;
    let mut owner = PgConnection::connect(&pg.admin_url()).await?;
    sqlx::query("INSERT INTO billing_test.billium_financial_session
        (id,tenant_id,installation_ref,epoch,external_owner_session_ref,deployment_generation,external_attachment_generation,authority_epoch,state)
        VALUES ('ses_01J00000000000000000000000',$1,'target',1,'recovery-owner',1,1,1,'recovery')")
        .bind(support::TENANT).execute(&mut owner).await?;
    let start = Instant::now();
    let secret = SigningKey::from_bytes(&[19; 32]);
    let verifier = Ed25519Verifier::new(HashMap::from([("source".into(), secret.verifying_key())]));
    let signer = Ed25519Signer::new("source".into(), secret);
    let importer = PgHistory::new(
        store.clone(),
        scope.clone(),
        "inst-test".into(),
        "legacy".into(),
        Box::new(verifier),
    )?;
    let export: HistoryExport = serde_json::from_slice(ARCHIVE)?;
    let archive = seal_archive(&signer, export)?;
    let preview = importer
        .execute(&scope, PreviewHistory(archive.clone()))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(preview.digest, DIGEST);
    assert_eq!(preview.rows.len(), 5);
    assert!(preview.rows.iter().all(|r| r.quarantine_reason.is_none()));
    let first = importer
        .dispatch(&scope, "batch-1", command(1, archive.clone())?)
        .await
        .map_err(|p| p.title)?;
    let replay = importer
        .dispatch(&scope, "batch-1", command(2, archive.clone())?)
        .await
        .map_err(|p| p.title)?;
    assert!(!first.replayed && replay.replayed);
    assert_eq!((first.id, &first.result), (replay.id, &replay.result));
    let ReceiptResult::Accepted { body, .. } = first.result else {
        return Err("snapshot refused".into());
    };
    assert_eq!(
        body.decode::<serde_json::Value>()?,
        serde_json::json!({"archiveDigest":DIGEST,"batchId":"batch-1","imported":5,"quarantined":0})
    );
    // BC-ID-05/06/07 and the independent valid-invoice-history source fixture.
    for (table, id, prefix, field, expected) in [
        (
            "billium_idempotency_receipt",
            "11",
            "cmd",
            "/result/body/receipt_ref",
            "allocation:a1",
        ),
        ("billium_allocation", "12", "alc", "/amount_minor", "2000"),
        (
            "billium_document_legal",
            "3001",
            "doc",
            "/legal_number",
            "HIST-2026-003001",
        ),
    ] {
        let key = HistoryKey {
            table: table.into(),
            source_id: id.into(),
            revision: "1".parse()?,
        };
        let row = importer
            .execute(&scope, key)
            .await
            .map_err(|p| p.title)?
            .ok_or("lost history")?;
        assert_eq!(row.alias.prefix(), prefix);
        assert!(row.quarantine_reason.is_none());
        assert_eq!(
            row.columns
                .decode::<serde_json::Value>()?
                .pointer(field)
                .and_then(|v| v.as_str()),
            Some(expected)
        );
    }
    let other = TenantScope::new(support::TENANT, "target", "seller-b", "test")?;
    assert_eq!(
        importer
            .dispatch(&other, "batch-1", command(3, archive)?)
            .await
            .err(),
        Some(ProblemCode::AuthDenied.into())
    );
    for (scope, expected) in [(&scope, (5, 1, 1, 1)), (&other, (0, 0, 0, 0))] {
        let mut tx = store.begin_read(scope).await?;
        let counts: (i64,i64,i64,i64) = sqlx::query_as("SELECT (SELECT count(*) FROM billium_history_row),
            (SELECT count(*) FROM billium_history_archive),(SELECT count(*) FROM billium_idempotency_receipt),
            (SELECT count(*) FROM billium_outbox_event)").fetch_one(tx.conn()).await?;
        assert_eq!(counts, expected);
        tx.commit().await?;
    }
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}
