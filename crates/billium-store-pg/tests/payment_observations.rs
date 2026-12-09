//! | Source at Billium a3910f4 | PASS-1 parity through PgPaymentObservations |
//! |---|---|
//! | BC-ENV-21 payment/observation/apply-gap-parked-then-drained | 1,3,2 parks 3 with 202, then commits captures of 1000, 3000, 5000 minor, one per revision. |
//! | payment/observation/apply-refund-before-charge-parked, migration 200005 | Park the detail until its charge, then compare the 3000 minor detail with the charge's refund basis. |
use std::{
    error::Error,
    time::{Duration, Instant},
};

use billium_core::{PrefixedUlid, UtcTimestamp, scan_json_strict};
use billium_ledger::{
    PaymentObservationCommand, PaymentObservationResult, ReadAppliedPayment, ReconcileRefunds,
    prepare_command,
};
use billium_platform::{JsonObject, ObservationGrant, ObservationOrigin};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{
    ObservationContext, ObservationProof, PaymentObservationContext, PgFinancialRunner,
    PgPaymentObservations, RefundReconciler, TenantScope,
};
use billium_testkit::TestPg19;
use serde_json::{Value, json};

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/receivables.rs"]
mod ledger_fixture;
#[path = "support/observation_history.rs"]
mod observation_history;
mod support;

const GAP: &str = include_str!("fixtures/apply-gap-parked-then-drained.jsonl");
const REFUND: &str = include_str!("fixtures/apply-refund-before-charge-parked.jsonl");

async fn receive(
    bus: &PgPaymentObservations,
    ctx: &mut PaymentObservationContext,
    seed: u64,
    bytes: &str,
) -> Result<PaymentObservationResult, Box<dyn Error>> {
    let candidate = PrefixedUlid::from_parts("ibx", 0, 0, seed)?;
    ctx.proof = Some(ObservationProof {
        content_digest: scan_json_strict(bytes.as_bytes())?.envelope_digest("contentDigest")?,
        proof_digest: format!("sha256:{seed:064x}"),
    });
    Ok(bus
        .dispatch(
            ctx,
            candidate.as_str(),
            PaymentObservationCommand::Receive {
                bytes: bytes.into(),
            },
        )
        .await
        .map_err(|problem| format!("payment observation candidate {seed} failed: {problem:?}"))?)
}

fn parked(result: PaymentObservationResult, status: &str) -> Result<(), Box<dyn Error>> {
    assert_eq!(result.status_code(), 202);
    let PaymentObservationResult::Parked(body) = result else {
        return Err("missing custody envelope".into());
    };
    let wire = body.canonical()?;
    let digest = scan_json_strict(wire.as_bytes())?.envelope_digest("digest")?;
    assert_eq!(
        body.decode::<Value>()?,
        json!({"schema":"ledger.observation_custody.v1","installationRef":"inst-test",
        "environment":"test","sellerRef":"seller-a","custodyStatus":status,"code":"billium.observation.parked","receipt":"none","digest":digest})
    );
    Ok(())
}

#[tokio::test]
async fn ordered_custody_assigns_totals_once_and_releases_refunds() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let start = Instant::now();
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "inst-test", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let stream = ObservationContext {
        financial: ledger_fixture::context(&scope)?,
        grant: ObservationGrant {
            channel: "payment.observation".into(),
            source: "embedded-commerz".into(),
            lineage: "L1".into(),
            partition: "part-1".into(),
            origin: Some(ObservationOrigin {
                owner: "owner-1".into(),
                account: "pa-1".into(),
                root: "op-1".into(),
            }),
        },
    };
    let recovery_ctx = PaymentObservationContext {
        stream: ObservationContext {
            financial: ledger_fixture::context(&scope)?,
            grant: stream.grant.clone(),
        },
        proof: None,
    };
    let mut ctx = PaymentObservationContext {
        stream,
        proof: None,
    };
    let at: UtcTimestamp = "2099-01-01T10:00:00Z".parse()?;
    let bus = PgPaymentObservations::new(store.clone(), at, vec!["feed".into()])?;
    let gap: Vec<_> = GAP.lines().collect();
    let first = receive(&bus, &mut ctx, 1, gap[0]).await?;
    assert!(
        matches!(first,PaymentObservationResult::Applied(r) if r=="observation:embedded-commerz:op-1#1")
    );
    parked(receive(&bus, &mut ctx, 3, gap[1]).await?, "parked_gap")?;
    let mut tx = store.begin_read(&scope).await?;
    let before: Vec<i64> =
        sqlx::query_scalar("SELECT captured_minor FROM billium_payment_revision")
            .fetch_all(tx.conn())
            .await?;
    tx.commit().await?;
    assert_eq!(before, [1000]);
    let downtime = Instant::now();
    pg.restart()?;
    let downtime = downtime.elapsed();
    let (_, second_store) = fixture.connect().await?;
    let peer = PgPaymentObservations::new(second_store, at, vec!["feed".into()])?;
    let (second, drain) = tokio::join!(
        receive(&bus, &mut ctx, 2, gap[2]),
        peer.dispatch(
            &recovery_ctx,
            "drain",
            PaymentObservationCommand::DrainParked
        )
    );
    drain.map_err(|p| p.title)?;
    assert!(
        matches!(second?,PaymentObservationResult::Applied(r) if r=="observation:embedded-commerz:op-1#2")
    );
    let replay = receive(&bus, &mut ctx, 4, gap[1]).await?;
    assert!(
        matches!(replay,PaymentObservationResult::Applied(r) if r=="observation:embedded-commerz:op-1#3")
    );
    let mut tx = store.begin_read(&scope).await?;
    let facts:Vec<(i64,i64,String,String)>=sqlx::query_as("SELECT v.revision,v.captured_minor,v.proof_digest,e.type
        FROM billium_payment_revision v JOIN billium_idempotency_receipt r ON r.id=v.receipt_id AND r.outcome='accepted'
        JOIN billium_outbox_event e ON e.receipt_id=r.id JOIN billium_outbox_delivery d ON d.message_id=e.id AND d.destination_ref='feed'
        ORDER BY v.revision").fetch_all(tx.conn()).await?;
    tx.commit().await?;
    assert_eq!(
        facts,
        [(1, 1000), (2, 3000), (3, 5000)].map(|(r, m)| (
            r,
            m,
            format!("sha256:{r:064x}"),
            "payment.outcome.v1".into()
        ))
    );
    let projected = store
        .execute(
            &scope,
            ReadAppliedPayment {
                source_authority: ctx.stream.grant.source.clone(),
                operation_ref: "op-1".into(),
            },
        )
        .await
        .expect("seller payment status")
        .expect("applied charge");
    assert_eq!(
        (projected.revision, projected.state.as_str(), projected.held),
        (3, "succeeded", false)
    );
    assert_eq!(
        [
            projected.requested,
            projected.authorized,
            projected.captured,
            projected.refunded
        ]
        .map(|m| m.minor),
        [10000, 10000, 5000, 0]
    );

    observation_history::retained_cash(&store, &bus, &mut ctx).await?;

    // Run the independent refund vector on a second authenticated source with the same operation refs.
    ctx.stream.grant.source = "remote-billium".into();
    for (index, line) in REFUND.lines().enumerate() {
        let mut v: Value = serde_json::from_str(line)?;
        v["sourceAuthority"] = json!(ctx.stream.grant.source);
        v["contentDigest"] =
            json!(scan_json_strict(v.to_string().as_bytes())?.envelope_digest("contentDigest")?);
        let got = receive(
            &bus,
            &mut ctx,
            10 + u64::try_from(index)?,
            &JsonObject::encode(&v)?.canonical()?,
        )
        .await?;
        if index == 0 {
            parked(got, "parked_dependency")?;
        } else {
            assert!(
                matches!(got,PaymentObservationResult::Applied(r) if r=="observation:remote-billium:op-1#1")
            );
        }
    }
    let job = PgFinancialRunner::new(store.clone(), RefundReconciler::new(at));
    let req = ReconcileRefunds {
        source_authority: ctx.stream.grant.source.clone(),
        payment_ref: "op-1".into(),
        received_through: at,
    };
    let report = job
        .dispatch(
            &ctx.stream.financial,
            "compare-refunds",
            prepare_command(ledger_fixture::id(20)?, &req)?,
        )
        .await
        .expect("compare the committed charge and refund details");
    let body: Value = ledger_fixture::accepted(&report)?.decode()?;
    assert_eq!(
        (
            &body["expected_minor"],
            &body["actual_minor"],
            &body["recorded"]
        ),
        (&json!("3000"), &json!("3000"), &json!(false))
    );
    assert!(
        start.elapsed() - downtime < Duration::from_secs(5),
        "PG-ready smoke took {:?}",
        start.elapsed()
    );
    eprintln!(
        "PG-ready payment observation smoke took {:?}",
        start.elapsed()
    );
    observation_history::refund_basis(&store, &bus, &mut ctx, at).await?;
    Ok(())
}
