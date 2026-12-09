//! | Pinned Billium source | Parity scenario |
//! |---|---|
//! | a3910f4 AdmissionIdentityTest::wire | checkout / intent-a, account-a, RUB 1.00, epoch 1: retries freeze one binding |
//! | a3910f4 ExecutionReadinessTest | absent host verification leaves zero new reservations and publications |
use billium_core::ProblemCode;
use billium_execution::{RegisterMerchant, Reservation};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{ExecutionContext, PgExecution, ReadReservation};
use std::{error::Error, sync::Arc};

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/receivables.rs"]
mod fixture;
#[path = "support/foreign_scopes.rs"]
mod isolation;
#[path = "execution_admission/provider.rs"]
mod provider;
#[path = "support/smoke_timer.rs"]
mod smoke_timer;
use smoke_timer::smoke;
mod support;

#[path = "support/execution.rs"]
mod execution_fixture;
use execution_fixture::{QualifiedHost, command, installation};

#[tokio::test]
async fn qualified_intent_reserves_once_and_missing_host_fails_closed() -> Result<(), Box<dyn Error>>
{
    let pg = billium_testkit::TestPg19::shared()?;
    let (fixture, store, scope, operator, writer, intent, lease) = installation(pg).await?;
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
    let first = smoke(open.dispatch(&writer, "reserve", command(3, intent.clone())))
        .await?
        .map_err(|p| p.title)?;
    let result: Reservation = fixture::accepted(&first)?.decode()?;
    assert_eq!(result.intent, intent);
    assert_eq!(result.admission, lease);
    pg.restart()?;
    let reopened = PgExecution::new(fixture.connect().await?.1, None);
    let mut historical = fixture::context(&scope)?;
    historical.session = None;
    let historical = ExecutionContext::new(historical, "checkout", false)?;
    let replay = reopened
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
    for scope in isolation::foreign_scopes(&scope)? {
        let foreign = ExecutionContext::new(fixture::context(&scope)?, "checkout", false)?;
        assert!(
            reopened
                .execute(&foreign, query())
                .await
                .map_err(|p| p.title)?
                .is_none()
        );
    }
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
    let mut rotated = lease.clone();
    rotated.merchant.revision_ref = "merchant-b".into();
    rotated.merchant.credential_revision_ref = "credential-2".into();
    rotated.merchant.route.routing_epoch = billium_core::DecimalId::new(2)?;
    rotated.merchant.route.executor_ref = "rotated-executor".into();
    let rotation = RegisterMerchant {
        previous_revision_ref: Some(lease.merchant.revision_ref.clone()),
        merchant: rotated.merchant.clone(),
        capacity: billium_core::Money::new(101, money.currency),
    };
    let (updated, historical) = tokio::join!(
        open.dispatch(&operator, "rotate", command(20, rotation)),
        reopened.dispatch(&writer, "reserve", command(23, intent.clone())),
    );
    fixture::accepted(&updated.map_err(|p| p.title)?)?;
    assert_eq!(
        fixture::accepted(&historical.map_err(|p| p.title)?)?.decode::<Reservation>()?,
        result
    );
    let left = PgExecution::new(
        store.clone(),
        Some(Arc::new(QualifiedHost(rotated.clone()))),
    );
    let right = PgExecution::new(
        fixture.connect().await?.1,
        Some(Arc::new(QualifiedHost(rotated.clone()))),
    );
    let contender = |n| {
        command(
            n,
            billium_execution::PaymentIntent {
                intent_ref: format!("intent-{n}"),
                operation_ref: format!("root-{n}"),
                merchant_revision_ref: rotated.merchant.revision_ref.clone(),
                money: billium_core::Money::new(1, money.currency),
                ..intent.clone()
            },
        )
    };
    let (a, b) = tokio::join!(
        left.dispatch(&writer, "last-a", contender(21)),
        right.dispatch(&writer, "last-b", contender(22))
    );
    let receipts = [a.map_err(|p| p.title)?, b.map_err(|p| p.title)?];
    assert_eq!(
        receipts
            .iter()
            .filter(|r| fixture::accepted(r).is_ok())
            .count(),
        1
    );
    assert_eq!(
        receipts
            .iter()
            .filter_map(|r| fixture::accepted(r).err())
            .collect::<Vec<_>>(),
        [ProblemCode::AuthorizationCapacityExceeded]
    );
    provider::partial_capture(open, &fixture, &writer, result).await?;
    Ok(())
}
