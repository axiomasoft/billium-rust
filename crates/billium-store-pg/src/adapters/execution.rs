mod fiscal;
pub use fiscal::PgFiscal;
mod callback;
mod original_replay;
mod provider;
mod reconciliation;
mod reconciliation_event;

use super::{
    collection::{self, egress},
    control_receipt::{applied, prepare, with_prefix},
    query::problem,
    receipt::unavailable,
};
use crate::{FinancialContext, PgFinancialRunner, PgStore, TenantTx};
use billium_collection::{CollectionConsentGuard, SOURCE_CONTEXT};
use billium_core::{Money, ProblemCode, UtcTimestamp};
use billium_execution::{
    ExecutionCommand, MerchantRevision, PaymentIntent, RegisterMerchant, Reservation,
    WriterAdmission, WriterLease, reserve_capacity, verify_lease,
};
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
    JsonObject, valid_reference,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use std::sync::Arc;

/// Authenticated owner namespace and permissions established by the host.
pub struct ExecutionContext {
    pub(super) financial: FinancialContext,
    pub(super) namespace: String,
    pub(super) manage: bool,
    pub(super) replay_original: bool,
}

impl ExecutionContext {
    /// Bind host-authorized scope. Only the registry operator receives manage authority.
    pub fn new(
        financial: FinancialContext,
        namespace: &str,
        manage: bool,
    ) -> Result<Self, ProblemCode> {
        if !valid_reference(namespace) {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(Self {
            financial,
            namespace: namespace.to_owned(),
            manage,
            replay_original: false,
        })
    }
    /// Enable only for a host principal separately granted execution.replay.
    pub fn with_original_replay_permission(mut self) -> Self {
        self.replay_original = true;
        self
    }
}

/// Look up the retained admission by source context and business intent.
pub struct ReadReservation {
    /// Originating business context.
    pub source_context: String,
    /// Business intent identity.
    pub intent_ref: String,
}

/// Installed execution registry, reservation bus and scoped historical reader.
pub struct PgExecution {
    store: PgStore,
    collection_guard: Option<Arc<dyn CollectionConsentGuard<FinancialContext>>>,
    absence: Option<Arc<dyn billium_execution::ProviderAbsenceVerifier<FinancialContext>>>,
    replay: Option<Arc<dyn billium_execution::OriginalReplayAuthority<FinancialContext>>>,
    active_driver: Option<String>,
    driver: Option<Arc<dyn billium_execution::PaymentDriver<FinancialContext>>>,
    writer: Option<Arc<dyn WriterAdmission<FinancialContext>>>,
    verifier: Option<Arc<dyn billium_execution::CallbackVerifier<FinancialContext>>>,
}

impl PgExecution {
    /// Bind the restricted pool and the host verifier. A missing verifier closes new admissions.
    pub fn new(store: PgStore, writer: Option<Arc<dyn WriterAdmission<FinancialContext>>>) -> Self {
        Self {
            store,
            writer,
            collection_guard: None,
            absence: None,
            replay: None,
            active_driver: None,
            driver: None,
            verifier: None,
        }
    }
    /// Bind the independently qualified provider report verifier.
    pub fn with_absence_verifier(
        mut self,
        host: Arc<dyn billium_execution::ProviderAbsenceVerifier<FinancialContext>>,
    ) -> Self {
        self.absence = Some(host);
        self
    }

    /// Bind separate authority to approve and consume an original request replay.
    pub fn with_original_replay_authority(
        mut self,
        host: Arc<dyn billium_execution::OriginalReplayAuthority<FinancialContext>>,
    ) -> Self {
        self.replay = Some(host);
        self
    }

    /// Install the qualified archive reader and provider signature verifier.
    pub fn with_callback_verifier(
        mut self,
        verifier: Arc<dyn billium_execution::CallbackVerifier<FinancialContext>>,
    ) -> Self {
        self.verifier = Some(verifier);
        self
    }

    /// Install live host consent verification for collection-origin egress.
    pub fn with_collection_guard(
        mut self,
        guard: Arc<dyn CollectionConsentGuard<FinancialContext>>,
    ) -> Self {
        self.collection_guard = Some(guard);
        self
    }

    /// Limit new admissions to the configured driver after merchant rotation.
    pub fn with_active_driver(mut self, driver_ref: String) -> Self {
        self.active_driver = Some(driver_ref);
        self
    }

    /// Install the host provider transport for this execution service.
    pub fn with_driver(
        mut self,
        driver: Arc<dyn billium_execution::PaymentDriver<FinancialContext>>,
    ) -> Self {
        self.driver = Some(driver);
        self
    }
}

async fn lookup(
    tx: &mut TenantTx,
    namespace: &str,
    source: &str,
    intent: &str,
) -> Result<Option<Reservation>, ProblemCode> {
    let row: Option<String> = sqlx::query_scalar(
        "SELECT body FROM billium_execution_reservation
        WHERE namespace=$1 AND source_context=$2 AND intent_ref=$3",
    )
    .bind(namespace)
    .bind(source)
    .bind(intent)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    row.map(|body| JsonObject::parse(body.as_bytes())?.decode())
        .transpose()
}

impl SemanticQuery<ReadReservation> for PgExecution {
    type Context = ExecutionContext;
    type Output = Option<Reservation>;
    fn execute<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        query: ReadReservation,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_read(&ctx.financial.scope)
                .await
                .map_err(problem)?;
            let found = lookup(
                &mut tx,
                &ctx.namespace,
                &query.source_context,
                &query.intent_ref,
            )
            .await?;
            tx.commit().await.map_err(problem)?;
            Ok(found)
        })
    }
}

struct Registry<'a>(&'a ExecutionContext, UtcTimestamp);

impl FinancialOperation<TenantTx> for Registry<'_> {
    const KIND: &'static str = "execution.merchant.register.v1";
    const MODULES: &'static [&'static str] = &["platform", "ledger", "execution"];
    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let registration: RegisterMerchant = cmd.input().decode()?;
        let merchant = &registration.merchant;
        merchant.validate()?;
        if registration.capacity.minor < 0 {
            return Err(ProblemCode::ValidationInvalid.into());
        }
        let namespace = &self.0.namespace;
        let revision = JsonObject::encode(merchant)?;
        let rows = sqlx::query(
            "INSERT INTO billium_execution_merchant_revision (id,namespace,revision_ref,body)
            VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
        )
        .bind(with_prefix(cmd.id(), "mer")?.as_str())
        .bind(namespace)
        .bind(&merchant.revision_ref)
        .bind(revision.canonical()?)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?
        .rows_affected();
        if rows != 1 {
            return Err(ProblemCode::IdempotencyConflict.into());
        }
        let capacity = registration.capacity;
        let result = if let Some(previous) = registration.previous_revision_ref {
            sqlx::query(
                "UPDATE billium_execution_capacity SET revision_ref=$1,ceiling_minor=$2
                WHERE namespace=$3 AND revision_ref=$4 AND currency=$5 AND held_minor <= $2",
            )
            .bind(&merchant.revision_ref)
            .bind(capacity.minor)
            .bind(namespace)
            .bind(previous)
            .bind(capacity.currency.to_string())
            .execute(tx.conn())
            .await
        } else {
            sqlx::query("INSERT INTO billium_execution_capacity (id,namespace,revision_ref,currency,ceiling_minor)
                VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING")
                .bind(with_prefix(cmd.id(),"cap")?.as_str()).bind(namespace).bind(&merchant.revision_ref)
                .bind(capacity.currency.to_string()).bind(capacity.minor).execute(tx.conn()).await
        };
        if result.map_err(unavailable)?.rows_affected() != 1 {
            return Err(ProblemCode::IdempotencyConflict.into());
        }
        Ok(applied(
            cmd,
            "execution.merchant.registered.v1",
            revision,
            self.1,
            true,
        )?)
    }
    // Registry changes and holds have no financial fact to project.
    async fn project(
        &self,
        _: &mut TenantTx,
        _: &FinancialCommand,
        _: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        Ok(())
    }
}

impl CommandBus<ExecutionCommand<RegisterMerchant>> for PgExecution {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;
    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        request: ExecutionCommand<RegisterMerchant>,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            if !ctx.manage {
                return Err(ProblemCode::AuthDenied.into());
            }
            let (cmd, key) = prepare(
                request.id,
                &[&ctx.financial.scope.installation, &ctx.namespace],
                key,
                &request.input,
            )?;
            PgFinancialRunner::new(self.store.clone(), Registry(ctx, request.at))
                .dispatch(&ctx.financial, &key, cmd)
                .await
        })
    }
}

struct Reserve<'a> {
    ctx: &'a ExecutionContext,
    at: UtcTimestamp,
    lease: Result<WriterLease, ProblemCode>,
    active_driver: Option<&'a str>,
}

impl FinancialOperation<TenantTx> for Reserve<'_> {
    const KIND: &'static str = "execution.intent.reserve.v1";
    const MODULES: &'static [&'static str] = Registry::MODULES;
    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let intent: PaymentIntent = cmd.input().decode()?;
        intent.validate()?;
        let namespace = &self.ctx.namespace;
        // All writers for the same namespace serialize here, including revision rotation.
        let (revision, currency, available): (String, String, i64) = sqlx::query_as(
            "SELECT revision_ref,currency,ceiling_minor-held_minor FROM billium_execution_capacity
             WHERE namespace=$1 FOR UPDATE",
        )
        .bind(namespace)
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .ok_or(ProblemCode::RecoveryRequired)?;
        let class = "execution.intent.reserved.v1";
        if let Some(stored) =
            lookup(tx, namespace, &intent.source_context, &intent.intent_ref).await?
        {
            if stored.intent != intent {
                return Err(ProblemCode::IdempotencyConflict.into());
            }
            return Ok(applied(
                cmd,
                class,
                JsonObject::encode(&stored)?,
                self.at,
                false,
            )?);
        }
        let lease = self.lease.as_ref().map_err(|p| *p)?;
        let session = self
            .ctx
            .financial
            .session
            .as_ref()
            .ok_or(ProblemCode::RecoveryRequired)?;
        let (body, now): (String, String) = sqlx::query_as(
            "SELECT body,
            to_char(clock_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
            FROM billium_execution_merchant_revision WHERE namespace=$1 AND revision_ref=$2",
        )
        .bind(namespace)
        .bind(revision)
        .fetch_one(tx.conn())
        .await
        .map_err(unavailable)?;
        let merchant: MerchantRevision = JsonObject::parse(body.as_bytes())?.decode()?;
        if self
            .active_driver
            .is_some_and(|driver| driver != merchant.driver_ref)
        {
            return Err(ProblemCode::CapabilityUnsupported.into());
        }
        verify_lease(
            lease,
            &merchant,
            &intent,
            &session.owner_session_ref,
            session.authority_epoch,
            now.parse().map_err(|_| ProblemCode::LookupUnavailable)?,
        )?;
        let balance = Money::new(
            available,
            currency
                .parse()
                .map_err(|_| ProblemCode::LookupUnavailable)?,
        );
        reserve_capacity(balance, intent.money)?;
        let reservation = Reservation {
            reservation_ref: with_prefix(cmd.id(), "exe")?,
            intent,
            admission: lease.clone(),
        };
        let body = JsonObject::encode(&reservation)?;
        let rows = sqlx::query("INSERT INTO billium_execution_reservation (id,namespace,revision_ref,source_context,intent_ref,operation_ref,body)
            VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING")
            .bind(reservation.reservation_ref.as_str()).bind(namespace).bind(&merchant.revision_ref)
            .bind(&reservation.intent.source_context).bind(&reservation.intent.intent_ref).bind(&reservation.intent.operation_ref)
            .bind(body.canonical()?).execute(tx.conn()).await.map_err(unavailable)?.rows_affected();
        if rows != 1 {
            return Err(ProblemCode::IdempotencyConflict.into());
        }
        if reservation.intent.source_context == SOURCE_CONTEXT {
            super::financial_runner::admit_modules(
                tx,
                collection::MODULES,
                billium_platform::OperationClass::NewIntent,
            )
            .await?;
            egress::record_route(tx, self.ctx, cmd, &reservation).await?;
        }
        sqlx::query(
            "UPDATE billium_execution_capacity SET held_minor=held_minor+$1 WHERE namespace=$2",
        )
        .bind(reservation.intent.money.minor)
        .bind(namespace)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
        Ok(applied(cmd, class, body, self.at, true)?)
    }
    async fn project(
        &self,
        _: &mut TenantTx,
        _: &FinancialCommand,
        _: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        Ok(())
    }
}

impl CommandBus<ExecutionCommand<PaymentIntent>> for PgExecution {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;
    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        request: ExecutionCommand<PaymentIntent>,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            let intent = request.input;
            let (cmd, key) = prepare(
                request.id,
                &[&ctx.financial.scope.installation, &ctx.namespace],
                key,
                &intent,
            )?;
            let existing = self
                .execute(
                    ctx,
                    ReadReservation {
                        source_context: intent.source_context.clone(),
                        intent_ref: intent.intent_ref.clone(),
                    },
                )
                .await?;
            let lease = match (&self.writer, existing, &ctx.financial.session) {
                (Some(host), None, Some(_)) => host
                    .verify(&ctx.financial, &ctx.namespace, &intent)
                    .await
                    .map_err(|p| p.code()),
                _ => Err(ProblemCode::RecoveryRequired),
            };
            PgFinancialRunner::new(
                self.store.clone(),
                Reserve {
                    ctx,
                    at: request.at,
                    lease,
                    active_driver: self.active_driver.as_deref(),
                },
            )
            .dispatch(&ctx.financial, &key, cmd)
            .await
        })
    }
}
