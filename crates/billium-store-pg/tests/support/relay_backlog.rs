use super::*;
use billium_store_pg::PgStore;

pub(super) async fn verify(
    fixture: &Fixture,
    store: &PgStore,
    scope: &TenantScope,
    admin: &mut PgConnection,
) -> Result<(), Box<dyn Error>> {
    let mut tx = store.begin_write(scope).await?;
    sqlx::query(
        "INSERT INTO billium_outbox_event(id,receipt_id,type,occurred_at,payload)
        SELECT 'evt_' || lpad(n::text,26,'0'), receipt_id,'relay.fixture',now(),'{}'
        FROM billium_outbox_command CROSS JOIN generate_series(1000,5095) n",
    )
    .execute(tx.conn())
    .await?;
    sqlx::query(
        "INSERT INTO billium_outbox_delivery(message_id,destination_ref)
        SELECT id, CASE WHEN right(id,4) IN ('1000','1001') THEN 'worker' ELSE 'backlog' END
        FROM billium_outbox_event",
    )
    .execute(tx.conn())
    .await?;
    tx.commit().await?;
    sqlx::raw_sql(
        "ANALYZE billing_test.billium_outbox_delivery; ANALYZE billing_test.billium_outbox_event",
    )
    .execute(&mut *admin)
    .await?;
    let mut locked = store.begin_write(scope).await?;
    let plan = concat!(
        "EXPLAIN (COSTS OFF) ",
        include_str!("../../src/adapters/relay_claim.sql")
    );
    let token = id("lse", 99)?;
    let now = "2099-01-01T00:00:00Z";
    let lines: Vec<String> = sqlx::query_scalar(plan)
        .bind("worker")
        .bind("evt")
        .bind(now)
        .bind(1_i64)
        .bind(60_i32)
        .bind(5_i32)
        .bind(token.as_str())
        .fetch_all(locked.conn())
        .await?;
    let plan = lines.join("\n");
    assert!(
        plan.contains("billium_outbox_delivery_due") && plan.contains("LockRows"),
        "{plan}"
    );
    let head: String = sqlx::query_scalar(
        "SELECT message_id FROM billium_outbox_delivery WHERE destination_ref='worker'
        ORDER BY available_at,message_id LIMIT 1 FOR UPDATE",
    )
    .fetch_one(locked.conn())
    .await?;
    let (_, worker) = fixture.connect().await?;
    let relay = PgRelay::new(worker, "worker".into(), 60, 5, 10)?;
    let claim = async |scope: &TenantScope| {
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            relay.dispatch(
                scope,
                token.as_str(),
                DeliveryCommand::Claim {
                    lane: DeliveryLane::Event,
                    now: now.parse()?,
                    limit: 2,
                },
            ),
        )
        .await?
        .map_err(|p| p.title)?;
        let DeliveryResult::Claimed(rows) = result else {
            return Err("expected claims".into());
        };
        Ok::<_, Box<dyn Error>>(
            rows.into_iter()
                .map(|row| row.id.to_string())
                .collect::<Vec<_>>(),
        )
    };
    for foreign in [
        TenantScope::new(TENANT, "inst", "seller-b", "test")?,
        TenantScope::new("ten_01J00000000000000000000001", "inst", "seller-a", "test")?,
    ] {
        assert!(claim(&foreign).await?.is_empty());
    }
    assert_eq!(claim(scope).await?, ["evt_00000000000000000000001001"]);
    locked.rollback().await?;
    assert_eq!(claim(scope).await?, [head]);
    // A non-bypassing owner cannot relay the application's backlog.
    sqlx::raw_sql(
        "CREATE ROLE relay_owner NOSUPERUSER NOBYPASSRLS;
        GRANT USAGE ON SCHEMA billing_test TO relay_owner;
        ALTER TABLE billing_test.billium_outbox_delivery OWNER TO relay_owner;
        SET ROLE relay_owner",
    )
    .execute(&mut *admin)
    .await?;
    let visible: i64 =
        sqlx::query_scalar("SELECT count(*) FROM billing_test.billium_outbox_delivery")
            .fetch_one(admin)
            .await?;
    assert_eq!(visible, 0);
    Ok(())
}
