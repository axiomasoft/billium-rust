#![cfg(test)]

//! PHP a3910f4 FiscalLifecycleTest and CaptureVoidCapacityTest parity through the PG command bus.
use billium_core::{Money, PrefixedUlid};
use billium_execution::{
    DispatchPayment, FiscalCommand, FiscalDriver, FiscalDriverBinding, FiscalIntent,
    FiscalOperation, FiscalOutcome, FiscalPolicy, FiscalReceiptKind, FiscalRoute, FiscalWork,
    PaymentAction, PaymentAttempt, PaymentDriver, ProviderOperation, ProviderOutcome,
    RegisterMerchant, Reservation, RunFiscal,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_store_pg::{FinancialContext, PgExecution, PgFiscal};
use execution_fixture::{QualifiedHost, command, installation};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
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
struct Driver {
    registrations: Mutex<Vec<FiscalIntent>>,
    lookups: std::sync::atomic::AtomicUsize,
    lookup_started: tokio::sync::Notify,
    resume_lookup: tokio::sync::Notify,
}

impl PaymentDriver<FinancialContext> for Driver {
    fn perform<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a str,
        _: &'a PaymentAttempt,
    ) -> PortFuture<'a, ProviderOutcome> {
        Box::pin(async { Ok(ProviderOutcome::Confirmed) })
    }

    fn find<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        ns: &'a str,
        attempt: &'a PaymentAttempt,
    ) -> PortFuture<'a, ProviderOutcome> {
        self.perform(ctx, ns, attempt)
    }
}

impl FiscalDriver<FinancialContext> for Driver {
    fn supports(&self, route: &FiscalRoute, _: bool) -> bool {
        route
            .binding()
            .is_some_and(|binding| binding.contract_version == "1")
    }

    fn register_receipt<'a>(
        &'a self,
        _: &'a FinancialContext,
        intent: &'a FiscalIntent,
    ) -> PortFuture<'a, FiscalOutcome> {
        Box::pin(async move {
            self.registrations.lock().unwrap().push(intent.clone());
            if intent.receipt_kind == FiscalReceiptKind::Sale {
                return Err(billium_core::ProblemCode::LookupUnavailable.into());
            }
            Ok(FiscalOutcome::Registered {
                receipt_ref: format!("receipt:{}", intent.external_id),
            })
        })
    }

    fn find_receipt<'a>(
        &'a self,
        _: &'a FinancialContext,
        intent: &'a FiscalIntent,
    ) -> PortFuture<'a, FiscalOutcome> {
        Box::pin(async move {
            assert_eq!(self.registrations.lock().unwrap().first(), Some(intent));
            if self
                .lookups
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                == 0
            {
                return Ok(FiscalOutcome::Unknown);
            }
            self.lookup_started.notify_one();
            self.resume_lookup.notified().await;
            Ok(FiscalOutcome::Unknown)
        })
    }

    fn verify_callback<'a>(
        &'a self,
        _: &'a FinancialContext,
        intent: &'a FiscalIntent,
        archive: &'a str,
    ) -> PortFuture<'a, FiscalOutcome> {
        Box::pin(async move {
            assert_eq!(archive, "verified-receipt-a");
            assert_eq!(self.registrations.lock().unwrap().first(), Some(intent));
            Ok(FiscalOutcome::Registered {
                receipt_ref: format!("receipt:{}", intent.external_id),
            })
        })
    }
}

#[tokio::test]
async fn fiscal_smoke() -> Result<(), Box<dyn std::error::Error>> {
    let (fixture, store, scope, operator, writer, intent, lease) =
        installation(billium_testkit::TestPg19::shared()?).await?;
    let driver = Arc::new(Driver::default());
    let execution = PgExecution::new(store.clone(), Some(Arc::new(QualifiedHost(lease.clone()))))
        .with_driver(driver.clone());
    let fiscal = PgFiscal::new(store.clone(), driver.clone());
    execution
        .dispatch(
            &operator,
            "merchant",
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
        .map_err(|p| p.title)?;
    let reserved = execution
        .dispatch(&writer, "reserve", command(2, intent.clone()))
        .await
        .map_err(|p| p.title)?;
    let root: Reservation = fixture::accepted(&reserved)?.decode()?;
    for (n, operation) in [(3, FiscalOperation::Capture), (4, FiscalOperation::Refund)] {
        let receipt = fiscal
            .dispatch(
                &operator,
                &format!("policy-{n}"),
                command(
                    n,
                    FiscalCommand::Configure(FiscalPolicy {
                        execution_profile: "remote-billium".into(),
                        operation,
                        version: 1,
                        route: FiscalRoute::FiscalDriver(FiscalDriverBinding {
                            driver_id: "driver".into(),
                            contract_version: "1".into(),
                        }),
                    }),
                ),
            )
            .await
            .map_err(|p| p.title)?;
        fixture::accepted(&receipt)?;
    }
    let mut issued = Vec::new();
    for (n, name, action, minor, kind) in [
        (10, "root-a", PaymentAction::Authorize, 100, None),
        (
            20,
            "capture-a",
            PaymentAction::Capture,
            50,
            Some(FiscalReceiptKind::Sale),
        ),
        (
            30,
            "refund-a",
            PaymentAction::Refund,
            50,
            Some(FiscalReceiptKind::Refund),
        ),
    ] {
        let payment = execution
            .dispatch(
                &writer,
                name,
                DispatchPayment {
                    command: command(
                        n,
                        ProviderOperation {
                            reservation_ref: root.reservation_ref.clone(),
                            operation_ref: name.into(),
                            action,
                            money: Money::new(minor, intent.money.currency),
                        },
                    ),
                    outcome_id: fixture::id(n + 1)?,
                },
            )
            .await
            .map_err(|p| p.title)?;
        let outcome: serde_json::Value = fixture::accepted(&payment)?.decode()?;
        let attempt: PrefixedUlid = serde_json::from_value(outcome["attemptRef"].clone())?;
        let prepared = fiscal
            .dispatch(
                &writer,
                name,
                command(n + 2, FiscalCommand::Prepare(attempt.clone())),
            )
            .await
            .map_err(|p| p.title)?;
        let body = fixture::accepted(&prepared)?;
        let Some(kind) = kind else {
            assert_eq!(body.canonical()?, r#"{"intent":null}"#);
            assert!(driver.registrations.lock().unwrap().is_empty());
            continue;
        };
        let prepared: FiscalIntent = body.decode()?;
        assert_eq!(prepared.effect.attempt_ref, attempt);
        assert_eq!(prepared.effect.operation_ref, name);
        assert_eq!(prepared.effect.root_operation_ref, "root-a");
        assert_eq!(prepared.receipt_kind, kind);
        assert_eq!(prepared.money.minor, 50);
        let work = |offset| RunFiscal {
            command: command(n + offset, FiscalWork::Register(prepared.id.clone())),
            outcome_id: fixture::id(n + offset + 1).unwrap(),
        };
        let registered = smoke(fiscal.dispatch(&writer, name, work(3)))
            .await?
            .map_err(|p| p.title)?;
        fixture::accepted(&registered)?;
        let replay = fiscal
            .dispatch(&writer, name, work(7))
            .await
            .map_err(|p| p.title)?;
        assert!(replay.replayed);
        assert_eq!(
            (replay.id, replay.result),
            (registered.id, registered.result)
        );
        let same = fiscal
            .dispatch(&writer, &format!("{name}-again"), work(5))
            .await
            .map_err(|p| p.title)?;
        fixture::accepted(&same)?;
        if kind == FiscalReceiptKind::Sale {
            billium_testkit::TestPg19::shared()?.restart()?;
            let restarted = PgFiscal::new(fixture.connect().await?.1, driver.clone());
            assert_eq!(
                restarted
                    .execute(&writer, prepared.id.clone())
                    .await
                    .map_err(|p| p.title)?
                    .unwrap()
                    .outcome,
                FiscalOutcome::Unknown
            );
            let lookup = |n, at: &str| RunFiscal {
                command: billium_execution::ExecutionCommand {
                    at: at.parse().unwrap(),
                    ..command(n, FiscalWork::LookupDue)
                },
                outcome_id: fixture::id(n + 1).unwrap(),
            };
            let early = restarted
                .dispatch(&writer, "early", lookup(50, "2026-11-17T00:00:59Z"))
                .await
                .map_err(|p| p.title)?;
            fixture::accepted(&early)?;
            assert_eq!(
                restarted
                    .execute(&writer, prepared.id.clone())
                    .await
                    .map_err(|p| p.title)?
                    .unwrap()
                    .outcome,
                FiscalOutcome::Unknown
            );
            let due = restarted
                .dispatch(&writer, "first-lookup", lookup(58, "2026-11-17T00:01:00Z"))
                .await
                .map_err(|p| p.title)?;
            fixture::accepted(&due)?;
            let early = fiscal
                .dispatch(
                    &writer,
                    "retry-too-early",
                    lookup(64, "2026-11-17T00:01:59Z"),
                )
                .await
                .map_err(|p| p.title)?;
            fixture::accepted(&early)?;
            assert_eq!(driver.lookups.load(std::sync::atomic::Ordering::SeqCst), 1);
            let due = restarted.dispatch(&writer, "due", lookup(52, "2026-11-18T00:00:00Z"));
            tokio::pin!(due);
            tokio::select! {
                result = &mut due => panic!("lookup unexpectedly completed: {result:?}"),
                ready = tokio::time::timeout(Duration::from_secs(3),driver.lookup_started.notified()) => {ready?;}
            }
            let callback = |n| RunFiscal {
                command: billium_execution::ExecutionCommand {
                    at: "2026-11-18T00:00:01Z".parse().unwrap(),
                    ..command(
                        n,
                        FiscalWork::Callback {
                            intent_ref: prepared.id.clone(),
                            archive_ref: "verified-receipt-a".into(),
                        },
                    )
                },
                outcome_id: fixture::id(n + 1).unwrap(),
            };
            for (n, key) in [(54, "late"), (56, "redelivery")] {
                let receipt = fiscal
                    .dispatch(&writer, key, callback(n))
                    .await
                    .map_err(|p| p.title)?;
                fixture::accepted(&receipt)?;
            }
            driver.resume_lookup.notify_one();
            fixture::accepted(&due.await.map_err(|p| p.title)?)?;
            for foreign in isolation::foreign_scopes(&scope)? {
                let outsider = billium_store_pg::ExecutionContext::new(
                    fixture::context(&foreign)?,
                    "checkout",
                    false,
                )?;
                assert!(
                    fiscal
                        .execute(&outsider, prepared.id.clone())
                        .await
                        .map_err(|p| p.title)?
                        .is_none()
                );
            }
            let outsider = billium_store_pg::ExecutionContext::new(
                fixture::context(&scope)?,
                "other-owner",
                false,
            )?;
            assert!(
                fiscal
                    .execute(&outsider, prepared.id.clone())
                    .await
                    .map_err(|p| p.title)?
                    .is_none()
            );
        }
        let persisted = fiscal
            .execute(&writer, prepared.id.clone())
            .await
            .map_err(|p| p.title)?
            .unwrap();
        assert_eq!(persisted.intent, prepared);
        assert_eq!(
            persisted.outcome,
            FiscalOutcome::Registered {
                receipt_ref: format!("receipt:{}", prepared.external_id)
            }
        );
        issued.push(prepared);
    }
    assert_eq!(*driver.registrations.lock().unwrap(), issued);
    assert_ne!(issued[0].external_id, issued[1].external_id);
    let sale = &issued[0];
    let correct = FiscalCommand::Correct(billium_execution::CorrectFiscal {
        parent_ref: sale.id.clone(),
        revision: 1,
        money: Money::new(7, sale.money.currency),
        reason: "receipt-adjustment".into(),
    });
    let receipt = fiscal
        .dispatch(&operator, "correction", command(60, correct.clone()))
        .await
        .map_err(|p| p.title)?;
    let corrected: FiscalIntent = fixture::accepted(&receipt)?.decode()?;
    assert_eq!(corrected.parent_ref.as_ref(), Some(&sale.id));
    assert_eq!(corrected.receipt_kind, FiscalReceiptKind::CorrectionSale);
    assert_eq!(corrected.effect, sale.effect);
    assert_ne!(corrected.external_id, sale.external_id);
    let same = fiscal
        .dispatch(&operator, "same-correction", command(61, correct))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(
        fixture::accepted(&same)?.decode::<FiscalIntent>()?,
        corrected
    );
    let mut tx = store.begin_read(&scope).await?;
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM billium_fiscal_intent),
                (SELECT count(*) FROM billium_fiscal_evidence),
                (SELECT count(*) FROM billium_outbox_event WHERE type='execution.fiscal_outcome_recorded')"
    ).fetch_one(tx.conn()).await?;
    tx.commit().await?;
    assert_eq!(counts, (3, 5, 5));
    assert_eq!(driver.lookups.load(std::sync::atomic::Ordering::SeqCst), 2);
    Ok(())
}
