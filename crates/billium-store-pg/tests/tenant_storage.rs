//! SellerScopedRlsTest at a3910f4 uses billing_test, seller-a, seller-b and test.
//! Exercise the real read port under a dedicated login, with both sellers populated.
use std::error::Error;
use std::time::{Duration, Instant};

use billium_core::PrefixedUlid;
use billium_store_pg::{
    BillingSchema, CommandLeaseEpoch, PgStore, SemanticQuery, TenantScope, migrate_platform,
};
use billium_testkit::TestPg19;
use sqlx::{
    Connection, PgConnection,
    postgres::{PgConnectOptions, PgPoolOptions},
};

const TENANT: &str = "ten_01J00000000000000000000000";

#[tokio::test]
async fn seller_reads_only_its_command_lease_in_configured_schema() -> Result<(), Box<dyn Error>> {
    let opts: PgConnectOptions = TestPg19::shared()?.admin_url().parse()?;
    let started = Instant::now();
    let mut owner = PgConnection::connect_with(&opts).await?;
    sqlx::query("CREATE ROLE billium_app LOGIN PASSWORD 'fixture' NOSUPERUSER NOBYPASSRLS")
        .execute(&mut owner)
        .await?;
    let schema = BillingSchema::new("billing_test")?;
    migrate_platform(owner, &schema).await?;

    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(opts.username("billium_app").password("fixture"))
        .await?;
    let store = PgStore::new(pool, schema);
    let seller_a = TenantScope::new(TENANT, "inst", "seller-a", "test")?;
    let seller_b = TenantScope::new(TENANT, "inst", "seller-b", "test")?;
    let key_a = format!("sha256:{}", "a".repeat(64));
    let key_b = format!("sha256:{}", "b".repeat(64));

    for (number, seller, ctx, key, epoch) in [
        (1, "seller-a", &seller_a, &key_a, 3_i64),
        (2, "seller-b", &seller_b, &key_b, 7_i64),
    ] {
        let id = PrefixedUlid::from_parts("lse", 0, 0, number)?;
        let mut tx = store.begin_write(ctx).await?;
        sqlx::query("INSERT INTO billium_feed_command_lease
            (id, tenant_id, installation_ref, seller_ref, environment, lease_key, lease_epoch, lease_until)
            VALUES ($1, $2, 'inst', $3, 'test', $4, $5, '2026-12-01T00:00:00Z')")
            .bind(id.as_str()).bind(TENANT).bind(seller).bind(key).bind(epoch)
            .execute(tx.conn()).await?;
        tx.commit().await?;
    }

    for (ctx, key, expected) in [
        (&seller_a, &key_a, Some(3)),
        (&seller_a, &key_b, None),
        (&seller_b, &key_b, Some(7)),
        (&seller_b, &key_a, None),
    ] {
        let found = store
            .execute(ctx, CommandLeaseEpoch(key.clone()))
            .await
            .map_err(|problem| problem.title)?;
        assert_eq!(found, expected);
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "storage smoke took {:?}",
        started.elapsed()
    );
    Ok(())
}
