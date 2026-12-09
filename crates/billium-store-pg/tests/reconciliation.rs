#![cfg(test)]

//! | Pinned donor | Scenario |
//! |---|---|
//! | Billium a3910f4 UnknownResultTest::test_certified_absence_requires_independent_retirement_and_the_entire_persisted_request_window | short-window stays unknown, complete closes only the original attempt, one provider call and zero cash facts |
use billium_core::{PrefixedUlid, ProblemCode};
use billium_execution::{
    AbsenceCertificate, DispatchPayment, PaymentAction, PaymentAttempt, PaymentDriver,
    ProviderAbsenceVerifier, ProviderOperation, ProviderOutcome, ReadReconciliation,
    ReconciliationPage, ReconciliationState, RegisterMerchant, RepairReceipt, Reservation,
    ReviewPage,
};
use billium_execution::{
    OriginalReplayAuthority, ReplayAuthorization, ReplayOriginal, WriterLease,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_store_pg::{FinancialContext, PgExecution};
use execution_fixture::{QualifiedHost, command, installation};
use std::{
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/execution.rs"]
mod execution_fixture;
#[path = "support/receivables.rs"]
mod fixture;
#[path = "support/foreign_scopes.rs"]
mod isolation;
#[path = "support/smoke_timer.rs"]
mod smoke_timer;
use smoke_timer::smoke;
mod support;

#[derive(Default)]
struct Host {
    sends: AtomicUsize,
    replays: AtomicUsize,
}
impl PaymentDriver<FinancialContext> for Host {
    fn perform<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a str,
        _: &'a PaymentAttempt,
    ) -> PortFuture<'a, ProviderOutcome> {
        self.sends.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err(ProblemCode::LookupUnavailable.into()) })
    }
    fn find<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a str,
        _: &'a PaymentAttempt,
    ) -> PortFuture<'a, ProviderOutcome> {
        panic!("retry before persisted due time")
    }
}

impl ProviderAbsenceVerifier<FinancialContext> for Host {
    fn verify_page<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        namespace: &'a str,
        state: &'a ReconciliationState,
        archive: &'a str,
    ) -> PortFuture<'a, ReconciliationPage> {
        Box::pin(async move {
            assert_eq!(ctx.scope.parts().2, "seller-a");
            assert_eq!(namespace, "checkout");
            let window = state.window.as_ref().unwrap();
            if archive == "ambiguous" {
                return Ok(ReconciliationPage {
                    cursor_in: None,
                    cursor_out: None,
                    item_refs: vec![],
                    ambiguous_lookup: true,
                    certificate: None,
                    retry_at: window.started_at,
                });
            }
            let short = match archive {
                "short-window" => true,
                "complete" => false,
                _ => return Err(ProblemCode::AuthDenied.into()),
            };
            let certificate = AbsenceCertificate {
                certificate_ref: format!("cert-{archive}"),
                certificate_digest: format!("sha256:{}", "ac".repeat(32)),
                attempt_ref: state.attempt.attempt_ref.clone(),
                merchant_revision_ref: "merchant-a".into(),
                qualification_evidence_ref: "qualification-a".into(),
                coverage_from: window.started_at,
                coverage_through: if short {
                    window.started_at
                } else {
                    window.deadline
                },
                expires_at: "2099-12-01T00:00:00Z".parse().unwrap(),
            };
            Ok(ReconciliationPage {
                cursor_in: if short { None } else { Some("page-two".into()) },
                cursor_out: short.then(|| "page-two".into()),
                item_refs: vec![],
                ambiguous_lookup: false,
                certificate: Some(certificate),
                retry_at: window.deadline,
            })
        })
    }
}

impl OriginalReplayAuthority<FinancialContext> for Host {
    fn authorize<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a str,
        original: &'a ReconciliationState,
        approval: &'a str,
        writer: &'a WriterLease,
    ) -> PortFuture<'a, ReplayAuthorization> {
        Box::pin(async move {
            assert_eq!(original.attempt.operation.operation_ref, "root-b");

            Ok(ReplayAuthorization {
                approval_ref: approval.into(),
                attempt_ref: original.attempt.attempt_ref.clone(),
                writer_lease_ref: writer.lease_ref.clone(),
                request_digest: format!("sha256:{}", "ab".repeat(32)),
                expires_at: if approval == "provider-ttl-expired" {
                    original.window.as_ref().unwrap().started_at
                } else {
                    assert_eq!(approval, "operator-approval-b");
                    writer.expires_at
                },
            })
        })
    }
    fn invoke<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a str,
        grant: &'a ReplayAuthorization,
    ) -> PortFuture<'a, ()> {
        assert_eq!(grant.approval_ref, "operator-approval-b");
        self.replays.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err(ProblemCode::LookupUnavailable.into()) })
    }
}

#[tokio::test]
async fn incomplete_review_retains_hold_and_only_certified_absence_releases_it()
-> Result<(), Box<dyn Error>> {
    let pg = billium_testkit::TestPg19::shared()?;
    let (fixture, store, scope, operator, worker, intent, mut lease) = installation(pg).await?;
    let mut tx = store.begin_read(&scope).await?;
    let short_deadline:String=sqlx::query_scalar("SELECT to_char((clock_timestamp()+interval '750 milliseconds') AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')").fetch_one(tx.conn()).await?;
    tx.commit().await?;
    lease.expires_at = short_deadline.parse()?;
    let host = Arc::new(Host::default());
    let service = PgExecution::new(store.clone(), Some(Arc::new(QualifiedHost(lease.clone()))))
        .with_driver(host.clone())
        .with_absence_verifier(host.clone());
    fixture::accepted(
        &service
            .dispatch(
                &operator,
                "register",
                command(
                    1,
                    RegisterMerchant {
                        previous_revision_ref: None,
                        merchant: lease.merchant,
                        capacity: intent.money,
                    },
                ),
            )
            .await
            .map_err(|p| p.title)?,
    )?;
    let root: Reservation = fixture::accepted(
        &service
            .dispatch(&worker, "reserve", command(2, intent.clone()))
            .await
            .map_err(|p| p.title)?,
    )?
    .decode()?;
    let pay = |n| DispatchPayment {
        command: command(
            n,
            ProviderOperation {
                reservation_ref: root.reservation_ref.clone(),
                operation_ref: intent.operation_ref.clone(),
                action: PaymentAction::Execute,
                money: intent.money,
            },
        ),
        outcome_id: fixture::id(n + 100).unwrap(),
    };
    assert_eq!(
        service
            .dispatch(&worker, "send", pay(3))
            .await
            .unwrap_err()
            .code(),
        ProblemCode::LookupUnavailable
    );
    let id = PrefixedUlid::from_parts("att", 0, 0, 3)?;
    let page = |n, archive: &str, prior| {
        command(
            n,
            ReviewPage {
                attempt_ref: id.clone(),
                previous_review: prior,
                archive_ref: archive.into(),
            },
        )
    };
    let short = smoke(service.dispatch(&worker, "short", page(4, "short-window", None)))
        .await?
        .map_err(|p| p.title)?;
    let review: RepairReceipt = fixture::accepted(&short)?.decode()?;
    assert_eq!(review.certificate_ref, None);
    assert_eq!(review.retry_at, Some(lease.expires_at));
    let state = service
        .execute(&worker, ReadReconciliation(id.clone()))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(state.outcome, None);
    for scope in isolation::foreign_scopes(&scope)? {
        let outsider =
            billium_store_pg::ExecutionContext::new(fixture::context(&scope)?, "checkout", false)?;
        assert_eq!(
            service
                .execute(&outsider, ReadReconciliation(id.clone()))
                .await
                .err()
                .ok_or("foreign reconciliation visible")?
                .code(),
            ProblemCode::ReferenceUnknown
        );
    }
    let capacity = async || -> Result<i64, Box<dyn Error>> {
        let mut tx = store.begin_read(&scope).await?;
        let held = sqlx::query_scalar(
            "SELECT held_minor FROM billium_execution_capacity WHERE namespace='checkout'",
        )
        .fetch_one(tx.conn())
        .await?;
        tx.commit().await?;
        Ok(held)
    };
    assert_eq!(capacity().await?, 100);
    assert_eq!(
        service
            .dispatch(&worker, "send", pay(5))
            .await
            .unwrap_err()
            .code(),
        ProblemCode::RecoveryRequired
    );
    assert_eq!(review.cursor_out.as_deref(), Some("page-two"));
    drop(service);
    let service = PgExecution::new(fixture.connect().await?.1, None)
        .with_driver(host.clone())
        .with_absence_verifier(host.clone());
    let recovered = service
        .execute(&worker, ReadReconciliation(id.clone()))
        .await
        .map_err(|p| p.title)?;
    let persisted = recovered.review.ok_or("missing review")?;
    assert_eq!(persisted.review_ref, review.review_ref);
    assert_eq!(persisted.cursor_out, review.cursor_out);
    assert_eq!(persisted.retry_at, review.retry_at);
    assert_eq!(recovered.window, state.window);
    let finish = |n| page(n, "complete", Some(review.review_ref.clone()));
    assert_eq!(
        service
            .dispatch(&worker, "early", finish(6))
            .await
            .unwrap_err()
            .code(),
        ProblemCode::RecoveryRequired
    );
    // Wait until the clock used for production admission crosses its persisted deadline.
    let mut tx = store.begin_read(&scope).await?;
    sqlx::query("SELECT pg_sleep_until($1::text::timestamptz)")
        .bind(short_deadline)
        .execute(tx.conn())
        .await?;
    tx.commit().await?;
    let competitor =
        PgExecution::new(fixture.connect().await?.1, None).with_absence_verifier(host.clone());
    let (a, b) = tokio::join!(
        service.dispatch(&worker, "finish", finish(7)),
        competitor.dispatch(&worker, "competing", finish(9))
    );
    let (winner, final_receipt, stale) = match (a, b) {
        (Ok(r), Err(e)) => ("finish", r, e),
        (Err(e), Ok(r)) => ("competing", r, e),
        _ => return Err("expected one terminal review".into()),
    };
    assert_eq!(stale.code(), ProblemCode::RecoveryRequired);
    let repair: RepairReceipt = fixture::accepted(&final_receipt)?.decode()?;
    assert_eq!(repair.certificate_ref.as_deref(), Some("cert-complete"));
    assert_eq!(repair.retry_at, None);
    let replay = service
        .dispatch(&worker, winner, finish(8))
        .await
        .map_err(|p| p.title)?;
    assert!(replay.replayed);
    assert_eq!(replay.result, final_receipt.result);
    assert_eq!(capacity().await?, 0);
    let state = service
        .execute(&worker, ReadReconciliation(id))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(state.outcome, Some(ProviderOutcome::Declined));
    let mut tx = store.begin_read(&scope).await?;
    let counts:(i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM billium_execution_recon_page),
        (SELECT count(*) FROM billium_execution_cash_effect),(SELECT count(*) FROM billium_outbox_event WHERE type='payment.certified_no_effect.v1')")
        .fetch_one(tx.conn()).await?;
    let payload: String = sqlx::query_scalar(
        "SELECT payload FROM billium_outbox_event WHERE type='payment.certified_no_effect.v1'",
    )
    .fetch_one(tx.conn())
    .await?;
    let payload: serde_json::Value = serde_json::from_str(&payload)?;
    assert_eq!(payload["status"], "failed-terminal");
    assert_eq!(payload["operationKind"], "charge");
    assert_eq!(
        payload["requested"],
        serde_json::json!({"amount":"1.00","currency":"RUB"})
    );
    assert_eq!(payload["certificateRef"], "cert-complete");
    tx.commit().await?;
    assert_eq!(counts, (2, 0, 1));
    assert_eq!(host.sends.load(Ordering::SeqCst), 1);
    // A second original has an ambiguous lookup and separate operator approval.
    let mut lease = state.attempt.reservation.admission;
    lease.expires_at = "2099-12-01T00:00:00Z".parse()?;
    let service = PgExecution::new(store.clone(), Some(Arc::new(QualifiedHost(lease))))
        .with_driver(host.clone())
        .with_absence_verifier(host.clone())
        .with_original_replay_authority(host.clone());
    let mut intent = intent;
    intent.intent_ref = "intent-b".into();
    intent.operation_ref = "root-b".into();
    let root: Reservation = fixture::accepted(
        &service
            .dispatch(&worker, "reserve-b", command(20, intent.clone()))
            .await
            .map_err(|p| p.title)?,
    )?
    .decode()?;
    let send = DispatchPayment {
        command: command(
            21,
            ProviderOperation {
                reservation_ref: root.reservation_ref,
                operation_ref: intent.operation_ref,
                action: PaymentAction::Execute,
                money: intent.money,
            },
        ),
        outcome_id: fixture::id(121)?,
    };
    assert_eq!(
        service
            .dispatch(&worker, "send-b", send)
            .await
            .unwrap_err()
            .code(),
        ProblemCode::LookupUnavailable
    );
    let id = PrefixedUlid::from_parts("att", 0, 0, 21)?;
    let ambiguous = service
        .dispatch(
            &worker,
            "ambiguous",
            command(
                22,
                ReviewPage {
                    attempt_ref: id.clone(),
                    previous_review: None,
                    archive_ref: "ambiguous".into(),
                },
            ),
        )
        .await
        .map_err(|p| p.title)?;
    let review: RepairReceipt = fixture::accepted(&ambiguous)?.decode()?;
    assert!(review.replay_eligible);
    let request = ReplayOriginal {
        attempt_ref: id,
        review_ref: review.review_ref,
        approval_ref: "operator-approval-b".into(),
    };
    assert_eq!(
        service
            .dispatch(&operator, "replay", command(23, request.clone()))
            .await
            .unwrap_err()
            .code(),
        ProblemCode::AuthDenied
    );
    let operator = operator.with_original_replay_permission();
    let expired = service
        .dispatch(
            &operator,
            "expired",
            command(
                26,
                ReplayOriginal {
                    approval_ref: "provider-ttl-expired".into(),
                    ..request.clone()
                },
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(expired.code(), ProblemCode::RecoveryRequired);
    assert_eq!(host.replays.load(Ordering::SeqCst), 0);
    let lost = service
        .dispatch(&operator, "replay", command(24, request.clone()))
        .await
        .unwrap_err();
    assert_eq!(lost.code(), ProblemCode::LookupUnavailable);
    drop(service);
    pg.restart()?;
    let restarted = PgExecution::new(fixture.connect().await?.1, None)
        .with_original_replay_authority(host.clone());
    let recovered = restarted
        .execute(&operator, ReadReconciliation(request.attempt_ref.clone()))
        .await
        .map_err(|p| p.title)?;
    let committed = recovered.latest_replay.ok_or("lost replay grant")?;
    assert_eq!(committed.attempt_ref, request.attempt_ref);
    assert_eq!(
        committed.request_digest,
        format!("sha256:{}", "ab".repeat(32))
    );
    let duplicate = restarted
        .dispatch(&operator, "replay", command(25, request))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(
        fixture::accepted(&duplicate)?.decode::<ReplayAuthorization>()?,
        committed
    );
    assert!(duplicate.replayed);
    assert_eq!(host.replays.load(Ordering::SeqCst), 1);
    assert_eq!(host.sends.load(Ordering::SeqCst), 2);
    Ok(())
}
