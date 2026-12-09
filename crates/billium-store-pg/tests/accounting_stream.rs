//! Commit order, checkpoint replay, recovery and durable subscriber progress under FORCE RLS.
use billium_core::{DecimalId, MoneyWire, PrefixedUlid, ProblemCode};
use billium_finbridge::{AckFacts, BackfillAccountingEvent, FactWatermark, ReadBalance, ReadFacts};
use billium_platform::{FinancialTransaction, JsonObject, OutboxEvent};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{PgStore, TenantScope, TenantTx};
use billium_testkit::TestPg19;
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection};
use std::{error::Error, time::Duration};

mod support;
type Result<T> = std::result::Result<T, Box<dyn Error>>;

async fn writer(fixture: &support::Fixture, scope: &TenantScope) -> Result<PgStore> {
    let (_, store) = fixture.connect().await?;
    Ok(store.with_accounting_export(
        scope.clone(),
        JsonObject::encode(&json!(
            {"taxabilityClass":"STANDARD_TAXABLE","priceIncludesVat":true}
        ))?,
    )?)
}

async fn capture(
    tx: &mut TenantTx,
    n: u64,
    effect: &str,
    amount: &str,
    currency: &str,
) -> Result<PrefixedUlid> {
    let id = PrefixedUlid::from_parts("evt", 0, 0, n)?;
    let receipt = PrefixedUlid::from_parts("cmd", 0, 0, n)?;
    sqlx::query(
        "INSERT INTO billium_idempotency_receipt (id,command_kind,command_key,digest)
        VALUES ($1,'payment.captured',$2,$3)",
    )
    .bind(receipt.as_str())
    .bind(n.to_string())
    .bind(format!("sha256:{n:064x}"))
    .execute(tx.conn())
    .await?;
    let payload = json!({"providerAccountRef":"merchant","providerEffectRef":effect,"buyerPartyRef":"buyer",
        "money":{"currency":currency,"amount":amount}});
    tx.append_event(
        &receipt,
        &OutboxEvent {
            id: id.clone(),
            topic: "payment.captured.v1".into(),
            occurred_at: "2026-01-01T08:00:00Z".parse()?,
            payload: JsonObject::encode(&payload)?,
        },
    )
    .await?;
    Ok(id)
}

async fn page(store: &PgStore, scope: &TenantScope, after: i64) -> Result<(i64, Vec<Value>)> {
    let page = store
        .execute(
            scope,
            ReadFacts {
                after_cursor: after,
                limit: 10,
            },
        )
        .await
        .map_err(|p| p.title)?;
    Ok((
        page.through,
        page.envelopes
            .iter()
            .map(|bytes| serde_json::from_slice(bytes))
            .collect::<std::result::Result<_, _>>()?,
    ))
}

async fn ack(store: &PgStore, scope: &TenantScope, through: i64) -> Result<i64> {
    Ok(store
        .dispatch(
            scope,
            &through.to_string(),
            AckFacts {
                subscriber: "books".into(),
                through: DecimalId::new(through)?,
            },
        )
        .await
        .map_err(|p| p.title)?
        .get())
}

// Replay source outbox entries in the known commit order, without reading accounting facts or checkpoints.
async fn check_balances(store: &PgStore, scope: &TenantScope, event_order: &[u64]) -> Result<()> {
    for currency in ["RUB", "EUR"] {
        let mut cash = 0;
        for (i, n) in std::iter::once(None)
            .chain(event_order.iter().copied().map(Some))
            .enumerate()
        {
            if let Some(n) = n {
                let mut tx = store.begin_read(scope).await?;
                let payload:String = sqlx::query_scalar("SELECT payload FROM billium_outbox_event WHERE id=$1 AND type='payment.captured.v1'")
                    .bind(PrefixedUlid::from_parts("evt",0,0,n)?.as_str()).fetch_one(tx.conn()).await?;
                let money: MoneyWire = serde_json::from_value(
                    serde_json::from_str::<Value>(&payload)?["money"].clone(),
                )?;
                if money.0.currency.as_str() == currency {
                    cash += money.0.minor;
                }
                tx.commit().await?;
            }
            let at_cursor_seq = i64::try_from(i)?;
            let balance = store
                .execute(
                    scope,
                    ReadBalance {
                        at_cursor_seq,
                        currency: currency.parse()?,
                    },
                )
                .await
                .map_err(|p| p.title)?;
            let balance = serde_json::to_value(balance)?;
            assert_eq!(balance["openReceivablesMinor"], "0");
            assert_eq!(balance["openExposuresMinor"], "0");
            assert_eq!(balance["unappliedCashMinor"], cash.to_string());
        }
    }
    Ok(())
}

#[tokio::test]
async fn reverse_commit_then_restart_and_backfill() -> Result<()> {
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let a = TenantScope::new(support::TENANT, "inst", "seller-a", "test")?;
    let b = TenantScope::new(support::TENANT, "inst", "seller-b", "test")?;
    let first = writer(&fixture, &a).await?;
    let second = writer(&fixture, &a).await?;
    let reader = writer(&fixture, &a).await?;
    let mut admin = PgConnection::connect(&pg.admin_url()).await?;
    // The first writer starts first. The second publishes first and holds the cursor lock.
    let mut slow = first.begin_write(&a).await?;
    let slow_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(slow.conn())
        .await?;
    let mut fast = second.begin_write(&a).await?;
    let fast_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(fast.conn())
        .await?;
    capture(&mut fast, 2, "second", "31.25", "EUR").await?;
    let finish_slow = async {
        capture(&mut slow, 1, "first", "44.00", "RUB").await?;
        slow.commit().await?;
        Ok::<_, Box<dyn Error>>(())
    };
    let release = async {
        loop {
            let blocked: bool = sqlx::query_scalar("SELECT $1 = ANY(pg_blocking_pids($2))")
                .bind(fast_pid)
                .bind(slow_pid)
                .fetch_one(&mut admin)
                .await?;
            if blocked {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(page(&reader, &a, 0).await?, (0, vec![]));
        fast.commit().await?;
        Ok::<_, Box<dyn Error>>(())
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::try_join!(finish_slow, release)
    })
    .await??;
    let (head, facts) = page(&reader, &a, 0).await?;
    assert_eq!(head, 2);
    assert_eq!(facts.len(), 2);
    for (fact, (cursor, amount)) in facts.iter().zip([("1", "31.25"), ("2", "44.00")]) {
        assert_eq!(fact["cursorSeq"], cursor);
        assert_eq!(fact["money"]["amount"], amount);
        assert_eq!(fact["sellerRef"], "seller-a");
    }
    assert_eq!(page(&reader, &a, 1).await?.1, &facts[1..]);
    assert_eq!(
        reader
            .execute(&b, FactWatermark)
            .await
            .map_err(|p| p.title)?,
        0
    );
    assert!(page(&reader, &b, 0).await?.1.is_empty());
    assert!(ack(&reader, &b, 2).await.is_err());
    let other = writer(&fixture, &b).await?;
    let mut tx = other.begin_write(&b).await?;
    capture(&mut tx, 3, "second", "99.00", "EUR").await?;
    tx.commit().await?;
    check_balances(&reader, &a, &[2, 1]).await?;
    check_balances(&other, &b, &[3]).await?;
    let absent = ReadBalance {
        at_cursor_seq: 2,
        currency: "EUR".parse()?,
    };
    assert_eq!(
        other.execute(&b, absent).await.err(),
        Some(ProblemCode::ValidationInvalid.into())
    );
    // Model a committed ack whose reply the caller lost. A stale ack after restart must return 2.
    let _lost_response = ack(&reader, &a, 2).await?;
    pg.restart()?;
    let restarted = writer(&fixture, &a).await?;
    assert_eq!(ack(&restarted, &a, 1).await?, 2);
    assert_eq!(ack(&restarted, &a, 2).await?, 2);
    assert_eq!(ack(&other, &b, 1).await?, 1);
    check_balances(&restarted, &a, &[2, 1]).await?;
    assert_eq!(page(&restarted, &a, 0).await?, (head, facts));

    let (_, disabled) = fixture.connect().await?;
    let mut tx = disabled.begin_write(&a).await?;
    let old = capture(&mut tx, 4, "pre-export", "1.23", "RUB").await?;
    tx.commit().await?;
    assert_eq!(page(&restarted, &a, 2).await?, (2, vec![]));
    let recover = || restarted.dispatch(&a, old.as_str(), BackfillAccountingEvent(old.clone()));
    assert_eq!(
        recover().await.err(),
        Some(ProblemCode::RecoveryRequired.into())
    );
    let mut admin = PgConnection::connect(&pg.admin_url()).await?;
    sqlx::query("INSERT INTO billing_test.billium_financial_session
        (id,tenant_id,installation_ref,epoch,external_owner_session_ref,deployment_generation,external_attachment_generation,authority_epoch,state)
        VALUES ('ses_01J00000000000000000000000',$1,'inst',1,'recovery-owner',1,1,1,'recovery')")
        .bind(support::TENANT).execute(&mut admin).await?;
    recover().await.map_err(|p| p.title)?;
    let recovered = page(&restarted, &a, 2).await?;
    assert_eq!(recovered.0, 3);
    assert_eq!(recovered.1.len(), 1);
    assert_eq!(recovered.1[0]["money"]["amount"], "1.23");
    recover().await.map_err(|p| p.title)?;
    let mut live = restarted.begin_write(&a).await?;
    capture(&mut live, 5, "pre-export", "1.23", "RUB").await?;
    live.commit().await?;
    assert_eq!(page(&restarted, &a, 2).await?, recovered);
    check_balances(&restarted, &a, &[2, 1, 4]).await?;
    Ok(())
}
