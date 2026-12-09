//! | Pinned Billium source | Parity scenario |
//! |---|---|
//! | a3910f4 AdmissionIdentityTest::wire | checkout / intent-a, account-a, RUB 1.00, epoch 1: retries freeze one binding |
//! | a3910f4 ExecutionReadinessTest | absent host verification leaves zero new reservations and publications |
use billium_core::{DecimalId, Money, ProblemCode};
use billium_execution::{
    ExecutionCommand, MerchantRevision, PaymentIntent, RegisterMerchant, Reservation,
    WriterAdmission, WriterLease,
};
use billium_platform::ExecutionRoute;
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_store_pg::{
    ExecutionContext, FinancialContext, PgExecution, ReadReservation, TenantScope,
};
use billium_testkit::TestPg19;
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

struct QualifiedHost(WriterLease);
impl WriterAdmission<FinancialContext> for QualifiedHost {
    fn verify<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        namespace: &'a str,
        intent: &'a PaymentIntent,
    ) -> PortFuture<'a, WriterLease> {
        Box::pin(async move {
            if ctx.scope.parts().2 != "seller-a"
                || namespace != "checkout"
                || intent.merchant_revision_ref != self.0.merchant.revision_ref
            {
                return Err(ProblemCode::AuthDenied.into());
            }
            Ok(self.0.clone())
        })
    }
}
fn command<C>(n: u64, input: C) -> ExecutionCommand<C> {
    ExecutionCommand {
        id: fixture::id(n).expect("fixture id"),
        at: "2026-11-17T00:00:00Z".parse().expect("fixture time"),
        input,
    }
}

#[tokio::test]
async fn qualified_intent_reserves_once_and_missing_host_fails_closed() -> Result<(), Box<dyn Error>>
{
    let pg = TestPg19::shared()?;
    let started = Instant::now();
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "inst", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query("INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
        VALUES ('mod_01J00000000000000000000002',$1,'inst','execution','accepting',1,1,1)")
        .bind(support::TENANT).execute(setup.conn()).await?;
    setup.commit().await?;
    let operator = ExecutionContext::new(fixture::context(&scope)?, "checkout", true)?;
    let writer = ExecutionContext::new(fixture::context(&scope)?, "checkout", false)?;
    let merchant = MerchantRevision {
        account_ref: "account-a".into(),
        revision_ref: "merchant-a".into(),
        route: ExecutionRoute {
            executor_ref: "remote-billium".into(),
            routing_epoch: DecimalId::new(1)?,
        },
        credential_revision_ref: "credential-1".into(),
        credential_ref: "secret://vault/merchant-a".into(),
        driver_ref: "driver-a".into(),
        qualification_evidence_ref: "qualification-a".into(),
    };
    let money = Money::new(100, "RUB".parse()?);
    let intent = PaymentIntent {
        source_context: "checkout".into(),
        intent_ref: "intent-a".into(),
        operation_ref: "root-a".into(),
        merchant_revision_ref: "merchant-a".into(),
        money,
    };
    let lease = WriterLease {
        lease_ref: "lease-1".into(),
        owner_session_ref: "owner-1".into(),
        authority_epoch: DecimalId::new(1)?,
        expires_at: "2099-12-01T00:00:00Z".parse()?,
        merchant: merchant.clone(),
    };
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
