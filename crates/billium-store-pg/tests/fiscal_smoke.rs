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
    time::{Duration, Instant},
};

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/execution.rs"]
mod execution_fixture;
#[path = "support/receivables.rs"]
mod fixture;
mod support;

#[derive(Default)]
struct Driver(Mutex<Vec<FiscalIntent>>);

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
            self.0.lock().unwrap().push(intent.clone());
            Ok(FiscalOutcome::Registered {
                receipt_ref: format!("receipt:{}", intent.external_id),
            })
        })
    }

    fn find_receipt<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a FiscalIntent,
    ) -> PortFuture<'a, FiscalOutcome> {
        Box::pin(async { Ok(FiscalOutcome::Unknown) })
    }

    fn verify_callback<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a FiscalIntent,
        _: &'a str,
    ) -> PortFuture<'a, FiscalOutcome> {
        Box::pin(async { Err(billium_core::ProblemCode::AuthDenied.into()) })
    }
}

#[tokio::test]
async fn fiscal_smoke() -> Result<(), Box<dyn std::error::Error>> {
    let (store, scope, operator, writer, intent, lease) =
        installation(billium_testkit::TestPg19::shared()?).await?;
    let started = Instant::now();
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
            assert!(driver.0.lock().unwrap().is_empty());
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
        let registered = fiscal
            .dispatch(&writer, name, work(3))
            .await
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
    assert_eq!(*driver.0.lock().unwrap(), issued);
    assert_ne!(issued[0].external_id, issued[1].external_id);
    let mut tx = store.begin_read(&scope).await?;
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM billium_fiscal_intent),
                (SELECT count(*) FROM billium_fiscal_evidence),
                (SELECT count(*) FROM billium_outbox_event WHERE type='execution.fiscal_outcome_recorded')"
    ).fetch_one(tx.conn()).await?;
    tx.commit().await?;
    assert_eq!(counts, (2, 2, 2));
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(5),
        "fiscal smoke after fixture setup: {elapsed:?}"
    );
    eprintln!("fiscal smoke after fixture setup: {elapsed:?}");
    Ok(())
}
