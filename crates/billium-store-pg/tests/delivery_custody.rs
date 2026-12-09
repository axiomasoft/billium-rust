//! PHP oracle a3910f4: CustodyProcessorTest::{test_a_duplicate_returns_the_same_result_ref_without_a_second_effect,
//! test_the_same_event_with_another_digest_is_preserved_apart_and_the_original_is_untouched}.
use std::{
    error::Error,
    time::{Duration, Instant},
};

use billium_core::{JcsError, PrefixedUlid, ProblemCode, UtcTimestamp, scan_json_strict};
use billium_platform::{
    CustodyDisposition, CustodyHandler, Delivery, DeliveryCommand, DeliveryLane, DeliveryResult,
    EventPublisher, FinancialTransaction, InboxCommand, InboxEffect, JsonObject, Observation,
    ObservationGrant, ObservationOrigin, OutboxCommand, OutboxEvent,
};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{
    AdoptedSession, FinancialContext, InboxQuery, ObservationContext, PgInbox, PgRelay,
    PruneEvents, ReadOutboxWatermark, TenantScope, TenantTx,
};
use billium_testkit::TestPg19;
use sqlx::{Connection, PgConnection};

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/crash.rs"]
mod crash;
#[path = "support/dependency_retry.rs"]
mod dependency_retry;
#[path = "support/relay_backlog.rs"]
mod relay_backlog;
mod support;
use support::{Fixture, TENANT};

const DESTINATION: &str = "consumer-1";
const RECEIPT: &str = "observation-accepted";

fn id(prefix: &str, seed: u64) -> Result<PrefixedUlid, ProblemCode> {
    PrefixedUlid::from_parts(prefix, 0, 0, seed).map_err(|_| ProblemCode::ValidationInvalid)
}

struct ApplyObservation;
impl CustodyHandler<TenantTx> for ApplyObservation {
    const MODULES: &'static [&'static str] = &["ledger"];

    async fn apply(
        &self,
        tx: &mut TenantTx,
        receipt_id: &PrefixedUlid,
        _: &Observation,
        _: &str,
    ) -> Result<InboxEffect, ProblemCode> {
        tx.append_event(
            receipt_id,
            &OutboxEvent {
                id: id("evt", 1)?,
                topic: "observation.accepted.v1".into(),
                occurred_at: "2026-01-01T10:00:00Z"
                    .parse()
                    .map_err(|_| ProblemCode::ValidationInvalid)?,
                payload: JsonObject::parse(br#"{"outcome":"accepted"}"#)?,
            },
        )
        .await?;
        tx.record_command(
            receipt_id,
            &OutboxCommand {
                id: id("cmd", 2)?,
                command_ref: "command-1".into(),
                business_ref: "operation-1".into(),
                owner_module: "ledger".into(),
                schema: "billium.command.v1".into(),
                command_type: "observation.complete".into(),
                payload: JsonObject::parse(b"{}")?,
            },
            &[DESTINATION.into()],
        )
        .await?;
        Ok(InboxEffect::Applied(RECEIPT.into()))
    }
}

struct Publisher(DeliveryLane, i64);
impl EventPublisher for Publisher {
    async fn publish(&self, destination: &str, claim: &Delivery) -> Result<(), ProblemCode> {
        assert_eq!(destination, DESTINATION);
        assert_eq!(claim.attempt, self.1);
        let expected = match self.0 {
            DeliveryLane::Event => (id("evt", 1)?, r#"{"outcome":"accepted"}"#),
            DeliveryLane::Command => (
                id("cmd", 2)?,
                concat!(
                    r#"{"businessRef":"operation-1","commandRef":"command-1","commandType":"observation.complete","payload":{},"#,
                    r#""payloadDigest":"sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a","schema":"billium.command.v1"}"#,
                ),
            ),
        };
        assert_eq!((&claim.id, claim.bytes.as_str()), (&expected.0, expected.1));
        Ok(())
    }
}

fn envelope(evidence: &str) -> Result<String, JcsError> {
    observation_bytes(evidence, "evt-L1-1", "L1", 1)
}

fn observation_bytes(
    evidence: &str,
    event: &str,
    lineage: &str,
    sequence: i64,
) -> Result<String, JcsError> {
    let source = format!(
        concat!(
            r#"{{"environment":"test","eventId":"{}","evidenceRef":"{}","installationRef":"inst","#,
            r#""operationRef":"operation-1","operationRevision":{},"partitionRef":"part-1","#,
            r#""providerAccountRef":"account-1","sellerRef":"seller-a","sourceAuthority":"provider","#,
            r#""sourceLineage":"{}","sourceSequence":{}}}"#,
        ),
        event, evidence, sequence, lineage, sequence
    );
    let digest = scan_json_strict(source.as_bytes())?.envelope_digest("contentDigest")?;
    Ok(format!(r#"{{"contentDigest":"{digest}",{}"#, &source[1..]))
}

fn receive(bytes: String, seed: u64) -> Result<InboxCommand, ProblemCode> {
    Ok(InboxCommand::Receive {
        partition_id: id("prt", seed)?,
        bytes,
        application_id: Some(id("cmd", seed)?),
    })
}

#[tokio::test]
async fn relay_and_inbox_preserve_custody_after_lost_ack() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let started = Instant::now();
    let fixture = Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(TENANT, "inst", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let mut context = ObservationContext {
        financial: FinancialContext {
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
        },
        grant: ObservationGrant {
            channel: "payment.observation".into(),
            source: "provider".into(),
            lineage: "L1".into(),
            partition: "part-1".into(),
            origin: Some(ObservationOrigin {
                owner: "owner-1".into(),
                account: "account-1".into(),
                root: "operation-1".into(),
            }),
        },
    };
    let inbox = PgInbox::new(store.clone(), ApplyObservation)
        .with_event_destinations(vec![DESTINATION.into()])?;

    let original = envelope("original")?;
    let changed = envelope("changed")?;
    let inbox_id = id("ibx", 1)?;
    let first = inbox
        .dispatch(&context, inbox_id.as_str(), receive(original.clone(), 1)?)
        .await
        .expect("production entry point");
    let replay = inbox
        .dispatch(
            &context,
            id("ibx", 3)?.as_str(),
            receive(original.clone(), 3)?,
        )
        .await
        .expect("production entry point");
    assert_eq!(replay.disposition, CustodyDisposition::Duplicate);
    assert_eq!(replay.id, first.id);
    assert_eq!(replay.result_ref.as_deref(), Some(RECEIPT));
    for _ in 0..2 {
        let conflict = inbox
            .dispatch(
                &context,
                id("ibx", 4)?.as_str(),
                receive(changed.clone(), 4)?,
            )
            .await
            .expect("production entry point");
        assert_eq!(conflict.disposition, CustodyDisposition::Conflict);
        assert_eq!(conflict.id, first.id);
    }
    assert_eq!(
        inbox
            .execute(&context, InboxQuery::Message(inbox_id.clone()))
            .await
            .expect("production entry point"),
        Some(original)
    );
    context.grant.origin.as_mut().expect("original owner").owner = "other-owner".into();
    assert_eq!(
        inbox
            .execute(&context, InboxQuery::Message(inbox_id))
            .await
            .expect("production entry point"),
        None
    );

    let mut owner = PgConnection::connect(&pg.admin_url()).await?;
    let quarantined: Vec<String> =
        sqlx::query_scalar("SELECT payload FROM billing_test.billium_inbox_conflict")
            .fetch_all(&mut owner)
            .await?;
    assert_eq!(quarantined, vec![changed]);
    let effects: i64 =
        sqlx::query_scalar("SELECT count(*) FROM billing_test.billium_money_commit_log")
            .fetch_one(&mut owner)
            .await?;
    assert_eq!(effects, 1);

    let cutoff = PruneEvents {
        before: "2026-12-01T00:00:00Z".parse()?,
        limit: 100,
    };
    assert_eq!(
        store
            .dispatch(&scope, "pending", cutoff)
            .await
            .expect("production entry point"),
        0
    );
    let relay = PgRelay::new(store.clone(), DESTINATION.into(), 60, 5, 10)?;
    let now: UtcTimestamp = "2099-01-01T00:00:00Z".parse()?;
    let abandoned = id("lse", 1)?;
    struct Interrupted(std::sync::Arc<tokio::sync::Notify>);
    impl EventPublisher for Interrupted {
        async fn publish(&self, destination: &str, delivery: &Delivery) -> Result<(), ProblemCode> {
            assert_eq!(destination, DESTINATION);
            assert_eq!(delivery.attempt, 1);
            self.0.notify_one();
            std::future::pending().await
        }
    }
    let started_publish = std::sync::Arc::new(tokio::sync::Notify::new());
    let publisher = Interrupted(started_publish.clone());
    let (worker_scope, token) = (scope.clone(), abandoned.clone());
    let worker = tokio::spawn(async move {
        relay
            .relay(
                &worker_scope,
                &token,
                DeliveryLane::Event,
                1,
                || now,
                &publisher,
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), started_publish.notified()).await?;
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    let recovery_start = Instant::now();
    crash::recover(pg, &mut owner).await?;
    let first_restart = recovery_start.elapsed();
    owner = PgConnection::connect(&pg.admin_url()).await?;
    let (_, resumed) = fixture.connect().await?;
    let relay = PgRelay::new(resumed, DESTINATION.into(), 60, 5, 10)?;
    let after_expiry: UtcTimestamp = "2099-01-01T00:01:00Z".parse()?;
    for (seed, lane, attempt) in [(2, DeliveryLane::Event, 2), (3, DeliveryLane::Command, 1)] {
        let (_, other_store) = fixture.connect().await?;
        let other = PgRelay::new(other_store, DESTINATION.into(), 60, 5, 10)?;
        let tokens = [id("lse", seed)?, id("lse", seed + 10)?];
        let publisher = Publisher(lane, attempt);
        let (a, b) = tokio::try_join!(
            relay.relay(&scope, &tokens[0], lane, 10, || after_expiry, &publisher),
            other.relay(&scope, &tokens[1], lane, 10, || after_expiry, &publisher)
        )
        .expect("relay takeover");
        assert_eq!(
            (
                a.claimed + b.claimed,
                a.delivered + b.delivered,
                a.failed + b.failed,
                a.stale + b.stale
            ),
            (1, 1, 0, 0)
        );
    }
    let recovery_start = Instant::now();
    crash::recover(pg, &mut owner).await?;
    owner = PgConnection::connect(&pg.admin_url()).await?;
    let restart_time = first_restart + recovery_start.elapsed();
    for lane in [DeliveryLane::Event, DeliveryLane::Command] {
        let result = relay
            .dispatch(
                &scope,
                id("lse", 40)?.as_str(),
                DeliveryCommand::Claim {
                    lane,
                    limit: 10,
                    now: after_expiry,
                },
            )
            .await
            .unwrap();
        assert!(matches!(result,DeliveryResult::Claimed(rows) if rows.is_empty()));
    }
    let old = relay
        .dispatch(
            &scope,
            abandoned.as_str(),
            DeliveryCommand::Finish {
                id: id("evt", 1)?,
                attempt: 1,
                now: after_expiry,
                delivered: true,
            },
        )
        .await
        .expect("stale ack");
    assert!(matches!(old, DeliveryResult::Changed(false)));
    let cutoff = PruneEvents {
        before: "2026-12-01T00:00:00Z".parse()?,
        limit: 100,
    };
    assert_eq!(
        store
            .dispatch(&scope, "delivered", cutoff)
            .await
            .expect("production entry point"),
        1
    );
    let watermark = store
        .execute(&scope, ReadOutboxWatermark)
        .await
        .expect("watermark");
    assert_eq!(watermark.pruned_ordinal, "1");
    let commands: i64 =
        sqlx::query_scalar("SELECT count(*) FROM billing_test.billium_outbox_command")
            .fetch_one(&mut owner)
            .await?;
    assert_eq!(commands, 1);
    eprintln!("Scoped custody and relay smoke: {:?}", started.elapsed());
    assert!(
        started.elapsed() - restart_time < Duration::from_secs(5),
        "smoke ran in {:?}",
        started.elapsed()
    );
    relay_backlog::verify(&fixture, &store, &scope, &mut owner).await?;
    context
        .grant
        .origin
        .as_mut()
        .expect("qualified origin")
        .owner = "owner-1".into();
    dependency_retry::verify(&store, &mut context).await?;
    Ok(())
}
