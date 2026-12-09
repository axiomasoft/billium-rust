//! PG 19 reproduction of the pinned idempotency.receipt_by_command_key benchmark.
mod support;

use billium_store_pg::TenantScope;
use billium_testkit::TestPg19;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, PgConnection, SqlSafeStr};
use std::{error::Error, time::Instant};

const QUERY: &str = "SELECT id::text, outcome, digest FROM billium_idempotency_receipt
    WHERE environment='test' AND seller_ref='bench-seller-a' AND command_kind='payment.execute.v1'
    AND command_key='bench-cmd-bench-seller-a-1' LIMIT 1";
const SELLERS: [&str; 3] = ["bench-seller-a", "bench-seller-b", "bench-seller-c"];

async fn measure(conn: &mut PgConnection) -> Result<Value, Box<dyn Error>> {
    sqlx::query("SET LOCAL enable_seqscan = off")
        .execute(&mut *conn)
        .await?;
    let explain = AssertSqlSafe(format!("EXPLAIN (COSTS OFF) {QUERY}")).into_sql_str();
    let plan: Vec<String> = sqlx::query_scalar(explain).fetch_all(&mut *conn).await?;
    let plan = plan.join("\n");
    assert!(
        plan.contains("Index") && !plan.contains("Seq Scan"),
        "{plan}"
    );
    let expected = format!("sha256:{}", "a".repeat(64));
    let mut samples = Vec::new();
    let started = Instant::now();
    for _ in 0..100 {
        let start = Instant::now();
        let (_, _, digest): (String, String, String) =
            sqlx::query_as(QUERY).fetch_one(&mut *conn).await?;
        samples.push(start.elapsed().as_nanos());
        assert_eq!(digest, expected);
    }
    let nanos = started.elapsed().as_nanos();
    samples.sort_unstable();
    Ok(json!({"plan":plan,"p95Nanos":samples[94].to_string(),
        "queriesPerSecond":(100_000_000_000u128/nanos).to_string()}))
}

#[tokio::test]
async fn scoped_receipt_lookup_uses_an_index_at_pinned_load() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    for (index, seller) in SELLERS.iter().enumerate() {
        let scope = TenantScope::new(support::TENANT, "inst-bench", seller, "test")?;
        let mut tx = store.begin_write(&scope).await?;
        sqlx::query(
            "INSERT INTO billium_idempotency_receipt(id,command_kind,command_key,digest)
            SELECT 'cmd_'||lpad(($1::int+n)::text,26,'0'),'payment.execute.v1',
            'bench-cmd-'||current_setting('billium.seller_ref')||'-'||n,'sha256:'||repeat('a',64)
            FROM generate_series(1,300) n",
        )
        .bind(i32::try_from(index)? * 300)
        .execute(tx.conn())
        .await?;
        tx.commit().await?;
    }
    let mut owner = PgConnection::connect(&pg.admin_url()).await?;
    sqlx::query("ANALYZE billing_test.billium_idempotency_receipt")
        .execute(&mut owner)
        .await?;
    let scope = TenantScope::new(support::TENANT, "inst-bench", SELLERS[0], "test")?;
    let mut tx = store.begin_read(&scope).await?;
    let rust = measure(tx.conn()).await?;
    tx.commit().await?;
    let mut report = json!({"schema":"billium.bench.query_plans.v1",
        "scenario":"idempotency.receipt_by_command_key","sellers":3,"rowsPerSeller":300,
        "samples":100,"rust":rust});
    if let Ok(url) = std::env::var("BILLIUM_BENCH_SOURCE_URL") {
        let mut conn = PgConnection::connect(&url).await?;
        let mut source = conn.begin().await?;
        let version: String = sqlx::query_scalar("SHOW server_version_num")
            .fetch_one(&mut *source)
            .await?;
        assert_eq!(version.parse::<u32>()? / 10_000, 19);
        for seller in SELLERS {
            sqlx::query("INSERT INTO public.billium_idempotency_receipt
                (environment,seller_ref,command_kind,command_key,digest,outcome,result,completed_at,financial_scope)
                SELECT 'test',$1,'payment.execute.v1','bench-cmd-'||$1||'-'||n,'sha256:'||repeat('a',64),
                'accepted','{}',now(),jsonb_build_object('environment','test','installationRef','inst-bench',
                'sellerRef',$1::text,'sourceAuthority','source-a','intentOwnerNamespace','remote-billium')
                FROM generate_series(1,300) n")
                .bind(seller).execute(&mut *source).await?;
        }
        sqlx::query("ANALYZE public.billium_idempotency_receipt")
            .execute(&mut *source)
            .await?;
        report["phpSchema"] = measure(&mut source).await?;
        source.rollback().await?;
    }
    println!("{report}");
    Ok(())
}
