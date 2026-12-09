//! PG 19 smoke for the MGATE-01 and CT-20 routing scenarios.
use std::{
    error::Error,
    time::{Duration, Instant},
};

use billium_core::{DecimalId, PrefixedUlid, ProblemCode};
use billium_platform::{ExecutionRoute, IntentBinding, ReceiptResult};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{
    CurrentRoute, LookupIntent, PgAuthorityRouter, RoutingChange, RoutingCommand, RoutingContext,
    TenantScope,
};
use billium_testkit::TestPg19;

mod support;
use support::{Fixture, TENANT};

fn intent(name: &str, route: &ExecutionRoute, original_charge_ref: Option<&str>) -> IntentBinding {
    IntentBinding {
        source_context: "checkout".into(),
        business_intent_ref: format!("intent-{name}"),
        operation_ref: format!("op-{name}"),
        route: route.clone(),
        merchant_account_ref: "acct".into(),
        binding_revision: "binding-v1".into(),
        command_key: format!("cmd-{name}"),
        payload_digest: format!("sha256:{}", "a".repeat(64)),
        original_charge_ref: original_charge_ref.map(str::to_owned),
    }
}

#[tokio::test]
async fn mgate_01_cutover_and_ct_20_refund_preserve_the_old_binding() -> Result<(), Box<dyn Error>>
{
    // AuthorityCutoverTest::test_mgate_01_epoch_barrier_keeps_original_owner_and_ct_20_refunds.
    let pg = TestPg19::shared()?;
    let started = Instant::now();
    let (_, store) = Fixture::install(pg).await?.connect().await?;
    let scope = TenantScope::new(TENANT, "inst", "seller", "test")?;
    let ctx = RoutingContext::new(scope.clone(), "consumer", true)?;
    let router = PgAuthorityRouter::new(store.clone());
    let send = async |n, key, change| {
        let request = RoutingCommand {
            id: PrefixedUlid::from_parts("cmd", 0, 0, n).unwrap(),
            occurred_at: "2026-12-01T00:00:00Z".parse().unwrap(),
            change,
        };
        router.dispatch(&ctx, key, request).await
    };
    let route = |executor: &str, epoch| ExecutionRoute {
        executor_ref: executor.into(),
        routing_epoch: DecimalId::new(epoch).unwrap(),
    };
    let old = route("embedded-owner", 4);
    let new = route("server-owner", 5);
    let charge = intent("old", &old, None);
    send(
        1,
        "initialize",
        RoutingChange::Initialize {
            route: old.clone(),
            inventory: vec![],
            inventory_seal_ref: "sealed-inventory:1".into(),
        },
    )
    .await
    .unwrap();
    let reserve = || RoutingChange::Reserve(charge.clone());
    let accepted = send(2, "charge", reserve()).await.unwrap();
    send(
        3,
        "advance",
        RoutingChange::Advance {
            expected: old.clone(),
            next: new.clone(),
        },
    )
    .await
    .unwrap();
    let repeated = send(4, "charge", reserve()).await.unwrap();
    assert!(repeated.replayed);
    assert_eq!(repeated.id, accepted.id);
    assert_eq!(
        router.execute(&ctx, CurrentRoute).await.unwrap(),
        Some(new.clone())
    );
    let rejected = send(
        5,
        "wrong-refund",
        RoutingChange::Reserve(intent("refund", &new, Some("op-old"))),
    )
    .await;
    assert_eq!(
        rejected.unwrap_err(),
        ProblemCode::IdempotencyConflict.into()
    );
    let refund = intent("refund", &old, Some("op-old"));
    let reserved = send(6, "refund", RoutingChange::Reserve(refund.clone()))
        .await
        .unwrap();
    let ReceiptResult::Accepted { body, .. } = reserved.result else {
        panic!("expected binding")
    };
    assert_eq!(body.decode::<IntentBinding>()?, refund);
    let lookup = || LookupIntent("op-old".into());
    assert_eq!(router.execute(&ctx, lookup()).await.unwrap(), Some(charge));
    let other = RoutingContext::new(scope.clone(), "another-consumer", false)?;
    assert_eq!(router.execute(&other, lookup()).await.unwrap(), None);
    let mut tx = store.begin_read(&scope).await?;
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT
        (SELECT count(*) FROM billium_idempotency_receipt),
        (SELECT count(*) FROM billium_outbox_event),
        (SELECT count(*) FROM billium_money_commit_log)",
    )
    .fetch_one(tx.conn())
    .await?;
    assert_eq!(counts, (4, 4, 0));
    eprintln!(
        "Routing smoke after PG readiness took {:?}",
        started.elapsed()
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    Ok(())
}
