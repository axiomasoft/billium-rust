//! | Donor | Source scenario | PG 19 result |
//! |---|---|---|
//! | Billium a3910f4, IdempotencyStoreTest::test_replay_after_restart_returns_the_original_receipt | Purge pool and rebuild runner | Same ID and body, one effect, changed input returns the original conflict |
//! | Billium a3910f4, OperationRunnerTest and migrations 100001, 100005–100007 | Commit or refuse and repair opaque lookup | Accepted root has one journal row and event, refused root keeps only its receipt, repeated repair restores the original |
use std::{
    collections::BTreeMap,
    error::Error,
    time::{Duration, Instant},
};

use billium_core::{DecimalId, PrefixedUlid, ProblemCode};
use billium_platform::{
    AppliedCommand, BusinessRefusal, FinancialCommand, FinancialOperation, JsonObject, ModuleState,
    ModuleStatus, ModuleTransitionEvidence, OpaqueReceipt, OperationClass, OutboxEvent,
    TransitionFacts,
};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{
    AdoptedSession, BackfillReceiptLookup, FinancialContext, ModuleOperator, ModuleTransition,
    PgFinancialRunner, PgModuleLifecycle, PreviewModule, ReadModule, TenantScope, TenantTx,
    TransitionModule,
};
use billium_testkit::TestPg19;
use sqlx::{Connection, PgConnection};

#[path = "support/active_session.rs"]
mod active_session;
mod support;
use active_session::install_active_session;
use support::{Fixture, TENANT};

const BODY: &str = r#"{"receiptRef":"opaque/1","metadata":{},"list":[]}"#;
const EXPECTED: &str =
    r#"{"body":{"list":[],"metadata":{},"receiptRef":"opaque/1"},"class":"test.receipt"}"#;

enum Effect {
    Accept,
    Refuse,
    ProjectionFailure,
    ReplayOnly,
}

impl FinancialOperation<TenantTx> for Effect {
    const KIND: &'static str = "ledger.test_effect";
    const MODULES: &'static [&'static str] = &["ledger", "platform"];

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        assert!(
            !matches!(self, Self::ReplayOnly),
            "a replay never runs the body"
        );
        // Use the existing seller-scoped lease as an observable domain mutation.
        sqlx::query("INSERT INTO billium_feed_command_lease
            (id, tenant_id, installation_ref, seller_ref, environment, lease_key, lease_until)
            VALUES ($1, current_setting('billium.tenant_id'), current_setting('billium.installation_ref'),
            current_setting('billium.seller_ref'), current_setting('billium.environment'), $2, '2026-12-01T00:00:00Z')")
            .bind(cmd.id().as_str().replacen("cmd_", "lse_", 1)).bind(cmd.digest())
            .execute(tx.conn()).await.map_err(|_| ProblemCode::LookupUnavailable)?;
        if matches!(self, Self::Refuse) {
            return Err(BusinessRefusal {
                problem: ProblemCode::RefundCapacityExceeded,
                detail: "no capacity".into(),
            });
        }
        let event = OutboxEvent {
            id: PrefixedUlid::parse(&cmd.id().as_str().replacen("cmd_", "evt_", 1))
                .map_err(|_| ProblemCode::ValidationInvalid)?,
            topic: "obligation.created.v1".into(),
            occurred_at: "2026-12-01T00:00:00Z"
                .parse()
                .map_err(|_| ProblemCode::ValidationInvalid)?,
            payload: JsonObject::parse(br#"{"effect":"once"}"#)?,
        };
        Ok(AppliedCommand {
            class: "test.receipt".into(),
            body: JsonObject::parse(BODY.as_bytes())?,
            events: vec![event],
        })
    }

    async fn project(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        _: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        sqlx::query(
            "UPDATE billium_feed_command_lease SET owner_ref='projected' WHERE lease_key=$1",
        )
        .bind(cmd.digest())
        .execute(tx.conn())
        .await
        .map_err(|_| ProblemCode::LookupUnavailable)?;
        if matches!(self, Self::ProjectionFailure) {
            return Err(ProblemCode::LookupUnavailable);
        }
        Ok(())
    }
}

fn command(seed: u64, body: &[u8]) -> Result<FinancialCommand, ProblemCode> {
    FinancialCommand::new(
        PrefixedUlid::from_parts("cmd", 0, 0, seed).map_err(|_| ProblemCode::ValidationInvalid)?,
        body,
    )
}

struct InstalledLedger;

impl ModuleTransitionEvidence<TenantTx> for InstalledLedger {
    async fn read(
        &self,
        _: &mut TenantTx,
        module: &str,
        _: ModuleStatus,
        _: Option<&str>,
    ) -> Result<Option<TransitionFacts>, ProblemCode> {
        Ok((module == "ledger").then(TransitionFacts::default))
    }
}

#[tokio::test]
async fn financial_command_survives_runner_restart() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let started = Instant::now();
    let fixture = Fixture::install(pg).await?;
    let (pool, store) = fixture.connect().await?;
    let scope = TenantScope::new(TENANT, "inst", "seller-a", "test")?;
    install_active_session(pg, &store, &scope).await?;
    let mut ctx = FinancialContext {
        scope: scope.clone(),
        session: Some(AdoptedSession {
            scope,
            owner_session_ref: "owner-1".into(),
            deployment_generation: 1,
            attachment_generation: 1,
            authority_epoch: 1,
            expires_at: "2099-12-01T00:00:00Z".parse()?,
            epoch: 1,
            certificate: "certificate:1".into(),
        }),
    };
    let runner = PgFinancialRunner::new(store.clone(), Effect::Accept);
    let first = runner
        .dispatch(&ctx, "k-restart", command(1, b"{}")?)
        .await
        .expect("admitted");
    assert!(!first.replayed);
    assert_eq!(first.result.canonical()?, EXPECTED);
    let refused = PgFinancialRunner::new(store.clone(), Effect::Refuse)
        .dispatch(&ctx, "k-stored", command(2, br#"{"action":2}"#)?)
        .await
        .expect("stored refusal");
    assert_eq!(
        refused.result.canonical()?,
        r#"{"detail":"no capacity","problem":"billium.refund.capacity_exceeded"}"#
    );
    let failed = PgFinancialRunner::new(store.clone(), Effect::ProjectionFailure)
        .dispatch(&ctx, "k-projection", command(3, br#"{"action":3}"#)?)
        .await
        .expect_err("projection aborts root");
    assert_eq!(failed, ProblemCode::LookupUnavailable.into());

    let lifecycle = PgModuleLifecycle::new(store.clone(), InstalledLedger)?;
    let operator = ModuleOperator {
        scope: ctx.scope.clone(),
        actor_ref: "authorized-operator".into(),
    };
    let target = ModuleState::Draining;
    let query = PreviewModule {
        module_id: "ledger".into(),
        target: Some(target),
        evidence_ref: None,
    };
    let preview = lifecycle.execute(&ctx.scope, query).await.unwrap();
    assert!(preview.blockers.is_empty());
    assert!(
        preview
            .still_served
            .contains(&OperationClass::HistoricalRead)
    );
    assert!(
        preview
            .still_served
            .contains(&OperationClass::UnknownResolution)
    );
    let transition = TransitionModule {
        id: PrefixedUlid::from_parts("cmd", 0, 0, 8)?,
        occurred_at: "2026-12-01T00:00:00Z".parse()?,
        request: ModuleTransition {
            module_id: "ledger".into(),
            target,
            expected_generation: DecimalId::new(1)?,
            evidence_ref: None,
            reason: "stop new work".into(),
        },
        cascade_ids: BTreeMap::new(),
    };
    let disabled = lifecycle
        .dispatch(&operator, "ledger-drain", transition)
        .await
        .unwrap();
    let state = lifecycle
        .execute(&ctx.scope, ReadModule("ledger".into()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (state.state, state.generation.get()),
        (ModuleState::Draining, 2)
    );
    let blocked = runner
        .dispatch(&ctx, "new-after-drain", command(9, b"{}")?)
        .await
        .unwrap_err();
    assert_eq!(blocked, ProblemCode::ModuleUnavailable.into());
    let mut read = store.begin_read(&ctx.scope).await?;
    let payload: String = sqlx::query_scalar("SELECT payload FROM billium_outbox_event WHERE type='platform.module.transitioned' AND receipt_id=$1")
        .bind(disabled.id.as_str()).fetch_one(read.conn()).await?;
    assert_eq!(
        payload,
        r#"{"transitions":[{"from":"accepting","generation":"2","moduleId":"ledger","to":"draining","transitionRef":"ledger-drain"}]}"#
    );
    read.commit().await?;
    eprintln!(
        "Lifecycle smoke after PG readiness took {:?}",
        started.elapsed()
    );
    drop(lifecycle);

    // Purge connections and recreate both the production store and command runner as in PHP.
    drop(runner);
    drop(store);
    pool.close().await;
    let (_, store) = fixture.connect().await?;
    let runner = PgFinancialRunner::new(store.clone(), Effect::ReplayOnly);
    ctx.session = None;
    let replay = runner
        .dispatch(&ctx, "k-restart", command(4, b"{}")?)
        .await
        .expect("historical replay");
    assert!(replay.replayed);
    assert_eq!(replay.id, first.id);
    assert_eq!(replay.result.canonical()?, EXPECTED);
    let replay = runner
        .dispatch(&ctx, "k-stored", command(5, br#"{"action":2}"#)?)
        .await
        .expect("refusal replay");
    assert!(replay.replayed);
    assert_eq!((replay.id, replay.result), (refused.id, refused.result));
    let conflict = runner
        .dispatch(&ctx, "k-restart", command(6, br#"{"changed":true}"#)?)
        .await
        .expect_err("same key, different input");
    assert_eq!(conflict, ProblemCode::IdempotencyConflict.into());
    let denied = runner
        .dispatch(&ctx, "k-new", command(7, b"{}")?)
        .await
        .expect_err("fresh write requires host admission");
    assert_eq!(denied, ProblemCode::InstallationQuarantined.into());

    let lookup = || OpaqueReceipt::new("test.receipt", "opaque/1");
    assert_eq!(
        store
            .execute(&ctx.scope, lookup()?)
            .await
            .expect("scoped lookup"),
        Some(first.clone())
    );
    let other = TenantScope::new(TENANT, "inst", "seller-b", "test")?;
    assert_eq!(
        store
            .execute(&other, lookup()?)
            .await
            .expect("other seller"),
        None
    );
    let mut read = store.begin_read(&ctx.scope).await?;
    let rows: (i64,i64,i64,i64,i64) = sqlx::query_as("SELECT
        (SELECT count(*) FROM billium_idempotency_receipt),
        (SELECT count(*) FROM billium_feed_command_lease WHERE owner_ref = 'projected'),
        (SELECT count(*) FROM billium_feed_command_lease),
        (SELECT count(*) FROM billium_money_commit_log WHERE kind='ledger.test_effect' AND session_epoch=1),
        (SELECT count(*) FROM billium_outbox_event)")
        .fetch_one(read.conn()).await?;
    assert_eq!(rows, (3, 1, 1, 1, 2));
    let payload: String = sqlx::query_scalar("SELECT payload FROM billium_outbox_event WHERE type='obligation.created.v1' AND receipt_id=$1")
        .bind(first.id.as_str()).fetch_one(read.conn()).await?;
    assert_eq!(payload, r#"{"effect":"once"}"#);
    read.commit().await?;

    // Reproduce an installation with historical receipts and a freshly expanded lookup table.
    let mut owner = PgConnection::connect(&pg.admin_url()).await?;
    sqlx::query("TRUNCATE billing_test.billium_opaque_receipt_lookup")
        .execute(&mut owner)
        .await?;
    assert_eq!(
        store
            .execute(&ctx.scope, lookup()?)
            .await
            .expect("before backfill"),
        None
    );
    for _ in 0..2 {
        assert_eq!(
            store
                .dispatch(
                    &ctx.scope,
                    first.id.as_str(),
                    BackfillReceiptLookup { after: None }
                )
                .await
                .expect("bounded backfill"),
            None
        );
    }
    assert_eq!(
        store
            .execute(&ctx.scope, lookup()?)
            .await
            .expect("repaired lookup"),
        Some(first)
    );
    let elapsed = started.elapsed();
    eprintln!("financial receipt smoke with PG 19 ready: {elapsed:?}");
    assert!(elapsed < Duration::from_secs(5), "smoke took {elapsed:?}");
    Ok(())
}
