//! PHP a3910f4 oracles: FeedPruneBootstrapTest::test_pruned_old_cursor_requires_bootstrap_and_retains_the_complete_tail
//! and FilteredFeedCompatibilityTest::test_unselected_empty_pages_advance_over_every_scanned_physical_row.
use std::{
    error::Error,
    num::NonZeroU32,
    sync::Arc,
    time::{Duration, Instant},
};

use billium_core::{PrefixedUlid, ProblemCode};
use billium_platform::{
    AcknowledgeBootstrap, AppliedCommand, BootstrapFeed, BusinessRefusal, EVENT_CONTRACT_REVISION,
    EVENT_ENVELOPE_SCHEMA, FeedContract, FeedFilter, FeedSelection, FeedSnapshotSource,
    FinancialCommand, FinancialOperation, JsonObject, OpenFeed, OutboxEvent, ReadFeed,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_store_pg::{
    AdoptedSession, FinancialContext, PgFeed, PgFinancialRunner, PruneEvents, TenantScope, TenantTx,
};
use billium_testkit::TestPg19;
use billium_wire::{Ed25519Signer, Ed25519Verifier};
use ed25519_dalek::SigningKey;
use sqlx::{Connection, PgConnection};
use tokio::sync::Notify;

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/lock_wait.rs"]
mod lock_wait;
mod support;
use support::{Fixture, TENANT};

const SELECTED: &str = "obligation.created.v1";
const UNSELECTED: &str = "invoice.issued.v1";
const SNAPSHOT: &str = "ledger.obligations";
const CATALOG: &[FeedContract] = &[
    FeedContract {
        event_type: SELECTED,
        snapshot_source: Some(SNAPSHOT),
    },
    FeedContract {
        event_type: UNSELECTED,
        snapshot_source: None,
    },
];

struct Publish {
    id: PrefixedUlid,
    topic: &'static str,
}

impl FinancialOperation<TenantTx> for Publish {
    const KIND: &'static str = "ledger.feed_oracle";
    const MODULES: &'static [&'static str] = &["ledger", "platform"];

    async fn apply(
        &self,
        _: &mut TenantTx,
        _: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        Ok(AppliedCommand {
            class: "ledger.receipt".into(),
            body: JsonObject::parse(b"{}")?,
            events: vec![OutboxEvent {
                id: self.id.clone(),
                topic: self.topic.into(),
                occurred_at: "2026-10-28T10:00:00Z"
                    .parse()
                    .map_err(|_| ProblemCode::ValidationInvalid)?,
                payload: JsonObject::parse(br#"{"outcome":"applied"}"#)?,
            }],
        })
    }

    async fn project(
        &self,
        _: &mut TenantTx,
        _: &FinancialCommand,
        _: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        Ok(())
    }
}

#[derive(Default)]
struct JournalSnapshot {
    entered: Notify,
    resume: Notify,
}

impl FeedSnapshotSource<TenantTx> for JournalSnapshot {
    fn snapshot<'a>(
        &'a self,
        tx: &'a mut TenantTx,
        key: &'a str,
        _: &'a FeedSelection,
    ) -> PortFuture<'a, Vec<JsonObject>> {
        Box::pin(async move {
            assert_eq!(key, SNAPSHOT);
            self.entered.notify_one();
            self.resume.notified().await;
            let rows: Vec<String> = sqlx::query_scalar(
                "SELECT jsonb_build_object('receiptRef', receipt_id)::text FROM billium_money_commit_log ORDER BY commit_no",
            ).fetch_all(tx.conn()).await.map_err(|_| ProblemCode::LookupUnavailable)?;
            rows.iter()
                .map(|row| JsonObject::parse(row.as_bytes()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(Into::into)
        })
    }
}

#[tokio::test]
async fn scoped_bootstrap_hands_off_to_the_complete_filtered_tail() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let started = Instant::now();
    let fixture = Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(TENANT, "inst", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_installation_state (id, tenant_id, installation_ref) VALUES
        ('ins_01J00000000000000000000000', $1, 'inst')",
    )
    .bind(TENANT)
    .execute(setup.conn())
    .await?;
    setup.commit().await?;

    let financial = FinancialContext {
        scope: scope.clone(),
        session: Some(AdoptedSession {
            scope: scope.clone(),
            owner_session_ref: "owner-1".into(),
            deployment_generation: 1,
            attachment_generation: 1,
            authority_epoch: 1,
            expires_at: "2099-12-01T00:00:00Z".parse()?,
            epoch: 1,
            certificate: "certificate:1".into(),
        }),
    };
    let reader = |store| {
        let sign_key = SigningKey::from_bytes(&[39; 32]);
        let verifier = Ed25519Verifier::new([("fixture".into(), sign_key.verifying_key())].into());
        PgFeed::new(
            store,
            Arc::new(Ed25519Signer::new("fixture".into(), sign_key)),
            Arc::new(verifier),
            CATALOG,
            NonZeroU32::new(60).unwrap(),
        )
    };
    let snapshot_source = Arc::new(JournalSnapshot::default());
    let feed = reader(store.clone()).with_snapshot_source(snapshot_source.clone());
    let id = |prefix, seed| PrefixedUlid::from_parts(prefix, 0, 0, seed);
    let publish = async |seed, topic| {
        let writer = PgFinancialRunner::new(
            store.clone(),
            Publish {
                id: id("evt", seed)?,
                topic,
            },
        );
        let receipt_id = id("cmd", seed)?;
        let command = FinancialCommand::new(receipt_id.clone(), b"{}")?;
        writer
            .dispatch(&financial, receipt_id.as_str(), command)
            .await
            .map_err(|problem| format!("{problem:?}"))?;
        Ok::<(), Box<dyn Error>>(())
    };
    publish(1, SELECTED)
        .await
        .map_err(|problem| format!("{problem:?}"))?;

    let open = |seed| {
        Ok::<_, Box<dyn Error>>(OpenFeed {
            subscription_ref: id("sub", seed)?,
            filter: FeedFilter {
                event_contract_revision: EVENT_CONTRACT_REVISION.into(),
                envelope_schemas: vec![EVENT_ENVELOPE_SCHEMA.into()],
                event_types: vec![SELECTED.into(), SELECTED.into()],
            },
        })
    };
    let selection = feed
        .dispatch(&scope, "open", open(1)?)
        .await
        .map_err(|problem| format!("{problem:?}"))?;
    assert_eq!(
        selection,
        feed.dispatch(&scope, "open", open(2)?)
            .await
            .map_err(|problem| format!("{problem:?}"))?
    );
    assert_eq!(
        selection.reference.selection_digest,
        "sha256:ee296db42071dc11e525d1e5539622b2cfa2720293cf2a637ace2436425216b7"
    );
    let bootstrap = |seed| {
        Ok::<_, Box<dyn Error>>(BootstrapFeed {
            reference: selection.reference.clone(),
            lease_ref: id("lse", seed)?,
            snapshot_ref: id("snp", seed)?,
        })
    };
    let (_, competing) = fixture.connect().await?;
    let unavailable = reader(competing.clone());
    assert_eq!(
        unavailable
            .dispatch(&scope, "bootstrap", bootstrap(1)?)
            .await
            .unwrap_err(),
        ProblemCode::RecoveryRequired.into()
    );
    let prune = || PruneEvents {
        before: "2026-10-29T00:00:00Z".parse().expect("cutoff"),
        limit: 100,
    };
    let mut admin = PgConnection::connect(&pg.admin_url()).await?;
    let race = async {
        snapshot_source.entered.notified().await;
        let pruning = competing.dispatch(&scope, "concurrent-prune", prune());
        let release = async {
            lock_wait::blocked_writer(&mut admin).await.unwrap();
            snapshot_source.resume.notify_one();
        };
        let (count, ()) = tokio::join!(pruning, release);
        assert_eq!(count.unwrap(), 1);
    };
    let (snapshot, ()) = tokio::join!(feed.dispatch(&scope, "bootstrap", bootstrap(1)?), race);
    let snapshot = snapshot.unwrap();
    let (_, fresh) = fixture.connect().await?;
    let feed = reader(fresh);
    assert_eq!(
        snapshot,
        feed.dispatch(&scope, "bootstrap", bootstrap(2)?)
            .await
            .map_err(|problem| format!("{problem:?}"))?
    );
    assert_eq!(snapshot.snapshot_digest, snapshot.digest()?);
    assert_eq!(snapshot.cursor.position.ordinal, 1);
    assert_eq!(
        snapshot.snapshots[SNAPSHOT],
        [JsonObject::parse(
            br#"{"receiptRef":"cmd_00000000000000000000000001"}"#
        )?]
    );

    // Commit the source tail after snapshot creation and before the snapshot is acknowledged.
    for (seed, topic) in [(2, UNSELECTED), (3, SELECTED), (4, UNSELECTED)] {
        publish(seed, topic)
            .await
            .map_err(|problem| format!("{problem:?}"))?;
    }
    assert_eq!(
        store
            .dispatch(&scope, "prune-active", prune())
            .await
            .unwrap(),
        0
    );
    for _ in 0..2 {
        feed.dispatch(
            &scope,
            "ack",
            AcknowledgeBootstrap {
                reference: selection.reference.clone(),
                lease_ref: snapshot.lease_ref.clone(),
                snapshot_digest: snapshot.snapshot_digest.clone(),
            },
        )
        .await
        .map_err(|problem| format!("{problem:?}"))?;
    }

    let read = |token| ReadFeed {
        reference: selection.reference.clone(),
        cursor: Some(token),
        limit: 1,
    };
    let other = TenantScope::new(TENANT, "inst", "seller-b", "test")?;
    assert_eq!(
        feed.execute(&other, read(snapshot.cursor.token.clone()))
            .await
            .expect_err("other seller"),
        ProblemCode::ReferenceUnknown.into()
    );
    let first = feed
        .execute(&scope, read(snapshot.cursor.token))
        .await
        .map_err(|problem| format!("{problem:?}"))?;
    assert!(first.events.is_empty() && first.has_more);
    assert_eq!(first.next_cursor.position.ordinal, 2);
    let second = feed
        .execute(&scope, read(first.next_cursor.token))
        .await
        .map_err(|problem| format!("{problem:?}"))?;
    assert_eq!(second.events.len(), 1);
    assert_eq!(second.events[0].id, id("evt", 3)?);
    assert_eq!(second.events[0].payload, r#"{"outcome":"applied"}"#);
    let third = feed
        .execute(&scope, read(second.next_cursor.token))
        .await
        .map_err(|problem| format!("{problem:?}"))?;
    assert!(third.events.is_empty() && !third.has_more);
    assert_eq!(third.next_cursor.position.ordinal, 4);
    assert_eq!(
        store
            .dispatch(&scope, "prune-acknowledged", prune())
            .await
            .map_err(|problem| format!("{problem:?}"))?,
        3
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    let mut replay_only = open(9)?;
    replay_only.filter.event_types = vec![UNSELECTED.into()];
    let replay_only = feed
        .dispatch(&scope, "replay-only", replay_only)
        .await
        .unwrap();
    let mut cmd = bootstrap(9)?;
    cmd.reference = replay_only.reference;
    assert_eq!(
        feed.dispatch(&scope, "past-floor", cmd).await.unwrap_err(),
        ProblemCode::RecoveryRequired.into()
    );
    let mut changed = read(third.next_cursor.token.clone());
    changed.reference.selection_digest = format!("sha256:{}", "0".repeat(64));
    assert_eq!(
        feed.execute(&scope, changed).await.unwrap_err(),
        ProblemCode::RecoveryRequired.into()
    );

    // Hold the lower xid open while another writer commits a higher xid.
    let mut early = competing.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_outbox_event(id,receipt_id,type,occurred_at,payload)
        VALUES ($1,$2,$3,now(),'{}')",
    )
    .bind(id("evt", 5)?.as_str())
    .bind(id("cmd", 1)?.as_str())
    .bind(SELECTED)
    .execute(early.conn())
    .await?;
    publish(6, SELECTED).await?;
    let token = third.next_cursor.token;
    let pending = feed.execute(&scope, read(token.clone())).await.unwrap();
    assert!(pending.events.is_empty());
    assert_eq!(pending.next_cursor.position, third.next_cursor.position);
    early.commit().await?;
    let first = feed.execute(&scope, read(token)).await.unwrap();
    assert_eq!(first.events[0].id, id("evt", 5)?);
    let (_, fresh) = fixture.connect().await?;
    let fresh = reader(fresh);
    let second = fresh
        .execute(&scope, read(first.next_cursor.token))
        .await
        .unwrap();
    assert_eq!(second.events[0].id, id("evt", 6)?);
    assert!(!second.has_more);

    let feed = reader(store.clone()).with_snapshot_source(snapshot_source.clone());
    snapshot_source.resume.notify_one();
    let expired = feed
        .dispatch(&scope, "will-expire", bootstrap(10)?)
        .await
        .unwrap();
    sqlx::query("UPDATE billing_test.billium_feed_bootstrap_lease SET expires_at=now()-interval '1 second' WHERE id=$1")
        .bind(expired.lease_ref.as_str()).execute(&mut admin).await?;
    assert_eq!(
        feed.execute(&scope, read(expired.cursor.token))
            .await
            .unwrap_err(),
        ProblemCode::RecoveryRequired.into()
    );
    assert_eq!(
        feed.dispatch(&scope, "will-expire", bootstrap(10)?)
            .await
            .unwrap_err(),
        ProblemCode::RecoveryRequired.into()
    );
    Ok(())
}
