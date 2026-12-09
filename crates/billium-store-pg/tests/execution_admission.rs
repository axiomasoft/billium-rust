//! | Pinned Billium source | Parity scenario |
//! |---|---|
//! | a3910f4 AdmissionIdentityTest::wire | checkout / intent-a, account-a, RUB 1.00, epoch 1: retries freeze one binding |
//! | a3910f4 ExecutionReadinessTest | absent host verification leaves zero new reservations and publications |
use billium_core::ProblemCode;
use billium_execution::{RegisterMerchant, Reservation};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{ExecutionContext, PgExecution, ReadReservation};
use std::{
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/receivables.rs"]
mod fixture;
#[path = "execution_admission/provider.rs"]
mod provider;
mod support;

#[path = "support/execution.rs"]
mod execution_fixture;
use execution_fixture::{QualifiedHost, command, installation};

#[tokio::test]
async fn qualified_intent_reserves_once_and_missing_host_fails_closed() -> Result<(), Box<dyn Error>>
{
    let pg = billium_testkit::TestPg19::shared()?;
    let started = Instant::now();
    let (store, scope, operator, writer, intent, lease) = installation(pg).await?;
    let merchant = lease.merchant.clone();
    let money = intent.money;
    let closed = PgExecution::new(store.clone(), None);
    let open = PgExecution::new(store.clone(), Some(Arc::new(QualifiedHost(lease.clone()))));
    let registration = RegisterMerchant {
        previous_revision_ref: None,
        merchant,
        capacity: money,
    };
    assert_eq!(
        open.dispatch(&writer, "register", command(1, registration.clone()))
            .await
            .err(),
        Some(ProblemCode::AuthDenied.into())
    );
    open.dispatch(&operator, "register", command(1, registration))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(
        closed
            .dispatch(&writer, "reserve", command(2, intent.clone()))
            .await
            .err(),
        Some(ProblemCode::RecoveryRequired.into())
    );
    let first = open
        .dispatch(&writer, "reserve", command(3, intent.clone()))
        .await
        .map_err(|p| p.title)?;
    let result: Reservation = fixture::accepted(&first)?.decode()?;
    assert_eq!(result.intent, intent);
    assert_eq!(result.admission, lease);
    let mut historical = fixture::context(&scope)?;
    historical.session = None;
    let historical = ExecutionContext::new(historical, "checkout", false)?;
    let replay = closed
        .dispatch(&historical, "reserve", command(4, intent.clone()))
        .await
        .map_err(|p| p.title)?;
    assert!(replay.replayed);
    assert_eq!((replay.id, replay.result), (first.id, first.result.clone()));
    let duplicate = closed
        .dispatch(&writer, "other-key", command(5, intent.clone()))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(duplicate.result, first.result);
    let query = || ReadReservation {
        source_context: "checkout".into(),
        intent_ref: "intent-a".into(),
    };
    assert_eq!(
        open.execute(&writer, query()).await.map_err(|p| p.title)?,
        Some(result.clone())
    );
    let foreign = ExecutionContext::new(fixture::context(&scope)?, "another-owner", false)?;
    assert!(
        open.execute(&foreign, query())
            .await
            .map_err(|p| p.title)?
            .is_none()
    );
    let mut changed = intent.clone();
    changed.money.minor = 1;
    assert_eq!(
        open.dispatch(&writer, "changed", command(6, changed.clone()))
            .await
            .err(),
        Some(ProblemCode::IdempotencyConflict.into())
    );
    changed.intent_ref = "intent-b".into();
    changed.operation_ref = "root-b".into();
    let refused = open
        .dispatch(&writer, "last-minor", command(7, changed))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(
        fixture::accepted(&refused).err(),
        Some(ProblemCode::AuthorizationCapacityExceeded)
    );
    let mut read = store.begin_read(&scope).await?;
    let counts:(i64,i64,i64,i64) = sqlx::query_as("SELECT held_minor,
        (SELECT count(*) FROM billium_execution_reservation),
        (SELECT count(*) FROM billium_outbox_event WHERE type='execution.intent.reserved.v1'),
        (SELECT count(*) FROM billium_idempotency_receipt WHERE command_kind='execution.intent.reserve.v1')
        FROM billium_execution_capacity").fetch_one(read.conn()).await?;
    read.commit().await?;
    assert_eq!(counts, (100, 1, 1, 3));
    provider::partial_capture(open, &writer, result).await?;
    assert!(started.elapsed() < Duration::from_secs(5));
    Ok(())
}
