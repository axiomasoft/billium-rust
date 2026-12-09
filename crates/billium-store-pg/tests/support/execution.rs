#![cfg(test)]

use super::{active_session, fixture, support};
use billium_core::{DecimalId, Money, ProblemCode};
use billium_execution::{
    ExecutionCommand, MerchantRevision, PaymentIntent, WriterAdmission, WriterLease,
};
use billium_platform::ExecutionRoute;
use billium_ports::PortFuture;
use billium_store_pg::{ExecutionContext, FinancialContext, PgStore, TenantScope};
use billium_testkit::TestPg19;
use std::error::Error;

pub(super) struct QualifiedHost(pub(super) WriterLease);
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
pub(super) fn command<C>(n: u64, input: C) -> ExecutionCommand<C> {
    ExecutionCommand {
        id: fixture::id(n).expect("fixture id"),
        at: "2026-11-17T00:00:00Z".parse().expect("fixture time"),
        input,
    }
}

pub(super) async fn installation(
    pg: &TestPg19,
) -> Result<
    (
        support::Fixture,
        PgStore,
        TenantScope,
        ExecutionContext,
        ExecutionContext,
        PaymentIntent,
        WriterLease,
    ),
    Box<dyn Error>,
> {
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
    Ok((fixture, store, scope, operator, writer, intent, lease))
}
