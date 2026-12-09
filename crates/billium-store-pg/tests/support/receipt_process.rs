//! An OS process disappears before or just after commit. Its exit code identifies
//! the last boundary reached even when the Rust test harness never regains control.
use super::*;
use billium_store_pg::{BillingSchema, PgStore};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::process::Command;

const CHILD_DB: &str = "BILLIUM_RECEIPT_CRASH_FIXTURE";
const CHILD_STAGE: &str = "BILLIUM_RECEIPT_CRASH_STAGE";
pub(super) const BEFORE_COMMIT: i32 = 71;
const AFTER_COMMIT: i32 = 72;

pub(super) async fn child(url: &str) -> Result<(), Box<dyn Error>> {
    let options = url
        .parse::<PgConnectOptions>()?
        .username("billium_app")
        .password("fixture");
    let store = PgStore::new(
        PgPoolOptions::new().connect_with(options).await?,
        BillingSchema::new("billing_test")?,
    );
    let ctx = context(TenantScope::new(TENANT, "inst", "lost-process", "test")?)?;
    let effect = match std::env::var(CHILD_STAGE)?.as_str() {
        "before" => Effect::ProcessExit,
        "after" => Effect::Accept,
        _ => return Err("invalid crash boundary".into()),
    };
    let receipt = PgFinancialRunner::new(store, effect)
        .dispatch(&ctx, "process", command(100, br#"{"process":true}"#)?)
        .await
        .map_err(|p| p.title)?;
    assert!(!receipt.replayed);
    std::process::exit(AFTER_COMMIT)
}

pub(super) fn child_url() -> Option<String> {
    std::env::var(CHILD_DB).ok()
}

pub(super) async fn verify(pg: &TestPg19, store: &PgStore) -> Result<(), Box<dyn Error>> {
    let ctx = context(TenantScope::new(TENANT, "inst", "lost-process", "test")?)?;
    for (stage, code, expected) in [("before", BEFORE_COMMIT, 0), ("after", AFTER_COMMIT, 1)] {
        let result = Command::new(std::env::current_exe()?)
            .args(["--exact", "financial_command_survives_runner_restart"])
            .env(CHILD_DB, pg.admin_url())
            .env(CHILD_STAGE, stage)
            .output()?;
        assert_eq!(
            result.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        let mut read = store.begin_read(&ctx.scope).await?;
        let rows: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT
            (SELECT count(*) FROM billium_idempotency_receipt),
            (SELECT count(*) FROM billium_feed_command_lease WHERE owner_ref='projected'),
            (SELECT count(*) FROM billium_money_commit_log),
            (SELECT count(*) FROM billium_outbox_event)",
        )
        .fetch_one(read.conn())
        .await?;
        assert_eq!(rows, (expected, expected, expected, expected));
    }
    let replay = PgFinancialRunner::new(store.clone(), Effect::ReplayOnly)
        .dispatch(&ctx, "process", command(101, br#"{"process":true}"#)?)
        .await
        .map_err(|p| p.title)?;
    assert!(replay.replayed);
    assert_eq!(
        replay.id,
        command(100, br#"{"process":true}"#)?.id().clone()
    );
    assert_eq!(replay.result.canonical()?, EXPECTED);
    Ok(())
}
