use super::*;
use billium_store_pg::PgStore;

pub(super) async fn resume(
    pg: &TestPg19,
    fixture: &Fixture,
    store: &PgStore,
    ctx: &FinancialContext,
) -> Result<(), Box<dyn Error>> {
    let mut tx = store.begin_write(&ctx.scope).await?;
    // Import pre-expansion receipts with valid ordered IDs and distinct lookup keys.
    sqlx::query(
        "INSERT INTO billium_idempotency_receipt (id, command_kind, command_key, digest)
        SELECT 'cmd_' || lpad(n::text,26,'0'), 'ledger.historical', n::text,
        'sha256:' || repeat('0',64) FROM generate_series(1000,2000) n",
    )
    .execute(tx.conn())
    .await?;
    sqlx::query(
        "UPDATE billium_idempotency_receipt SET outcome='accepted', session_epoch=1,
        completed_at=now(), result=json_build_object('class','history','body',
        json_build_object('receiptRef',command_key))::text WHERE command_kind='ledger.historical'",
    )
    .execute(tx.conn())
    .await?;
    tx.commit().await?;
    let mut admin = PgConnection::connect(&pg.admin_url()).await?;
    sqlx::query("TRUNCATE billing_test.billium_opaque_receipt_lookup")
        .execute(&mut admin)
        .await?;
    let through = "cmd_00000000000000000000002000";
    let scan = async |store: &PgStore, after| {
        store
            .dispatch(&ctx.scope, through, BackfillReceiptLookup { after })
            .await
            .map_err(|p| p.title)
    };
    let (_, second) = fixture.connect().await?;
    let runner = PgFinancialRunner::new(second, Effect::Live);
    let writer = async {
        let start = Instant::now();
        let receipt = runner
            .dispatch(ctx, "live-backfill", command(500_000, br#"{"live":true}"#)?)
            .await
            .map_err(|p| p.title)?;
        Ok::<_, Box<dyn Error>>((receipt, start.elapsed()))
    };
    let (page, live) = tokio::join!(scan(store, None), writer);
    let (live, elapsed) = live?;
    assert!(!live.replayed);
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "writer took {elapsed:?}"
    );
    let checkpoint = page?.ok_or("historical page should be full")?;
    // Two completed test receipts precede the imported range (one refused).
    assert_eq!(checkpoint.as_str(), "cmd_00000000000000000000001997");
    let (_, restarted) = fixture.connect().await?;
    assert_eq!(scan(&restarted, None).await?, Some(checkpoint.clone()));
    assert_eq!(scan(&restarted, Some(checkpoint.clone())).await?, None);
    let mut read = restarted.begin_read(&ctx.scope).await?;
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),
        count(*) FILTER (WHERE receipt_class='history'), count(*) FILTER (WHERE receipt_id=$1)
        FROM billium_opaque_receipt_lookup",
    )
    .bind(live.id.as_str())
    .fetch_one(read.conn())
    .await?;
    assert_eq!(counts, (1003, 1001, 1));
    eprintln!(
        "backfill checkpoint={checkpoint:?}, concurrent writer={elapsed:?}, indexed={counts:?}"
    );
    Ok(())
}
