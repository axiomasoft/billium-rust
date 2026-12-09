use billium_core::{PrefixedUlid, ProblemCode};
use billium_platform::{
    CommandReceipt, FinancialCommand, FinancialOperation, FinancialTransaction, ModuleManifest,
    ModuleState, OperationClass, OutboxEvent, run_admitted, valid_reference,
};
use billium_ports::{CommandBus, PortFuture};
use sqlx::Row;

use super::{
    module_lifecycle::module_barrier,
    publication::{checked_destinations, enqueue},
    query::problem,
    receipt::{claim, complete, unavailable},
};
use crate::{FinancialContext, PgStore, TenantTx};

/// Production command bus for an installed operation. Each dispatch opens one
/// root transaction on the store's restricted application pool.
pub struct PgFinancialRunner<H> {
    store: PgStore,
    handler: H,
    event_destinations: Vec<String>,
}

impl<H> PgFinancialRunner<H> {
    /// Bind the handler and its atomic fact projection to the PostgreSQL runner.
    pub fn new(store: PgStore, handler: H) -> Self {
        Self {
            store,
            handler,
            event_destinations: Vec::new(),
        }
    }

    /// Register destinations for events produced by this installed operation.
    pub fn with_event_destinations(
        mut self,
        destinations: Vec<String>,
    ) -> Result<Self, ProblemCode> {
        self.event_destinations = checked_destinations(destinations)?;
        Ok(self)
    }
}

impl<H: FinancialOperation<TenantTx>> CommandBus<FinancialCommand> for PgFinancialRunner<H> {
    type Context = FinancialContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        key: &'a str,
        command: FinancialCommand,
    ) -> PortFuture<'a, Self::Receipt> {
        Box::pin(async move {
            let mut tx = self.store.begin_write(&ctx.scope).await.map_err(problem)?;
            if !valid_reference(key) {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            if let Some(replay) = claim(&mut tx, H::KIND, key, &command).await? {
                tx.commit().await.map_err(problem)?;
                return Ok(replay);
            }
            let epoch = admit(&mut tx, ctx, H::MODULES, H::CLASS).await?;

            tx.event_destinations.clone_from(&self.event_destinations);
            let result = run_admitted(&mut tx, &self.handler, &command).await?;
            complete(&mut tx, &command, &result, Some(epoch)).await?;
            tx.commit().await.map_err(problem)?;
            Ok(CommandReceipt {
                id: command.id().clone(),
                replayed: false,
                result,
            })
        })
    }
}

pub(super) async fn admit(
    tx: &mut TenantTx,
    ctx: &FinancialContext,
    modules: &[&str],
    class: OperationClass,
) -> Result<i64, ProblemCode> {
    module_barrier(tx, false).await?;
    let token = ctx.session.as_ref();
    let current = sqlx::query(
        "SELECT epoch, state, activation_certificate_ref, external_owner_session_ref,
               deployment_generation, external_attachment_generation, authority_epoch,
               clock_timestamp() < $1::text::timestamptz AS unexpired
          FROM billium_financial_session
        ORDER BY epoch DESC LIMIT 1 FOR SHARE",
    )
    .bind(token.map(|t| t.expires_at.to_string()))
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::RecoveryRequired)?;
    let token = token.ok_or(ProblemCode::InstallationQuarantined)?;
    if token.scope != ctx.scope
        || !current
            .try_get::<bool, _>("unexpired")
            .map_err(unavailable)?
    {
        return Err(ProblemCode::InstallationQuarantined);
    }
    let epoch = current.try_get::<i64, _>("epoch").map_err(unavailable)?;
    let state: &str = current.try_get("state").map_err(unavailable)?;
    if epoch != token.epoch
        || state != "active"
        || current
            .try_get::<&str, _>("external_owner_session_ref")
            .map_err(unavailable)?
            != token.owner_session_ref
        || current
            .try_get::<i64, _>("deployment_generation")
            .map_err(unavailable)?
            != token.deployment_generation
        || current
            .try_get::<i64, _>("external_attachment_generation")
            .map_err(unavailable)?
            != token.attachment_generation
        || current
            .try_get::<i64, _>("authority_epoch")
            .map_err(unavailable)?
            != token.authority_epoch
    {
        return Err(ProblemCode::RecoveryRequired);
    }
    let certificate: Option<&str> = current
        .try_get("activation_certificate_ref")
        .map_err(unavailable)?;
    if certificate != Some(&token.certificate) {
        return Err(ProblemCode::InstallationQuarantined);
    }

    admit_modules(tx, modules, class).await?;
    Ok(epoch)
}

pub(super) async fn admit_modules(
    tx: &mut TenantTx,
    modules: &[&str],
    class: OperationClass,
) -> Result<(), ProblemCode> {
    let states = sqlx::query_as::<_, (String, String)>(
        "SELECT module_id,state FROM billium_module_state WHERE module_id = ANY($1) ORDER BY module_id FOR SHARE")
        .bind(modules).fetch_all(tx.conn()).await.map_err(unavailable)?;
    let manifest = ModuleManifest::packaged()?;
    if states.len() != modules.len()
        || states.iter().any(|(module, state)| {
            ModuleState::from_stored(state)
                .is_none_or(|state| !manifest.admits(module, state, class))
        })
    {
        return Err(ProblemCode::ModuleUnavailable);
    }
    Ok(())
}

impl FinancialTransaction for TenantTx {
    async fn begin_body(&mut self) -> Result<(), ProblemCode> {
        sqlx::query("SAVEPOINT financial_body")
            .execute(self.conn())
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn discard_body(&mut self) -> Result<(), ProblemCode> {
        sqlx::query("ROLLBACK TO SAVEPOINT financial_body")
            .execute(self.conn())
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn append_event(
        &mut self,
        receipt_id: &PrefixedUlid,
        event: &OutboxEvent,
    ) -> Result<(), ProblemCode> {
        if event.id.prefix() != "evt" || !valid_reference(&event.topic) {
            return Err(ProblemCode::ValidationInvalid);
        }
        sqlx::query(
            "INSERT INTO billium_outbox_event (id, receipt_id, type, occurred_at, payload)
        VALUES ($1,$2,$3,$4::text::timestamptz,$5)",
        )
        .bind(event.id.as_str())
        .bind(receipt_id.as_str())
        .bind(&event.topic)
        .bind(event.occurred_at.to_string())
        .bind(event.payload.canonical()?)
        .execute(self.conn())
        .await
        .map_err(unavailable)?;
        if let Some(export) = self.accounting.clone() {
            export.publish(self, receipt_id, event).await?;
        }
        let destinations = self.event_destinations.clone();
        enqueue(self, &event.id, &destinations).await
    }
}

impl billium_ports::SemanticQuery<crate::CheckLedgerAdmission> for PgStore {
    type Context = FinancialContext;
    type Output = ();
    fn execute<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        _: crate::CheckLedgerAdmission,
    ) -> PortFuture<'a, ()> {
        Box::pin(async move {
            let mut tx = self.begin_write(&ctx.scope).await.map_err(problem)?;
            admit(
                &mut tx,
                ctx,
                &["platform", "ledger"],
                OperationClass::ObservedFactRecording,
            )
            .await?;
            tx.commit().await.map_err(problem)
        })
    }
}
