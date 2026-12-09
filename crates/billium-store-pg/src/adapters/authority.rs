use billium_core::{DecimalId, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::{
    CommandReceipt, ExecutionRoute, IntentBinding, JsonObject, valid_reference,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use serde::Serialize;

use super::{
    control_receipt::{prepare, record, with_prefix},
    query::problem,
    receipt::{claim, unavailable},
};
use crate::{PgStore, TenantScope, TenantTx};

const KIND: &str = "platform.authority.route";
const CONFLICT: ProblemCode = ProblemCode::IdempotencyConflict;

/// Caller scope established by the host routing authorization.
pub struct RoutingContext {
    scope: TenantScope,
    namespace: String,
    manage: bool,
}

impl RoutingContext {
    /// Bind the owner namespace and whether this host may install or advance a barrier.
    pub fn new(scope: TenantScope, namespace: &str, manage: bool) -> Result<Self, ProblemCode> {
        if !valid_reference(namespace) {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(Self {
            scope,
            namespace: namespace.into(),
            manage,
        })
    }
}

/// A previously admitted intent to import before opening a routing scope.
#[derive(Serialize)]
pub struct SeedIntent {
    /// Internal bnd_ row ID allocated by the host.
    pub id: PrefixedUlid,
    /// Original immutable binding, including tombstoned business intent identities.
    pub binding: IntentBinding,
}

/// A privileged bootstrap or barrier change, or a request to reserve before dispatch.
#[derive(Serialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum RoutingChange {
    /// Open a scope from the host's verified, complete inventory (charges before refunds).
    Initialize {
        /// Initial executor and epoch.
        route: ExecutionRoute,
        /// Previously reserved intents.
        inventory: Vec<SeedIntent>,
        /// Reference verified by the operator's inventory authorization.
        inventory_seal_ref: String,
    },
    /// Compare-and-set the next epoch.
    Advance {
        /// Expected current executor and epoch.
        expected: ExecutionRoute,
        /// Next executor and epoch.
        next: ExecutionRoute,
    },
    /// Freeze a new charge or refund binding.
    Reserve(IntentBinding),
}

/// The approved routing operation and host-issued metadata.
pub struct RoutingCommand {
    /// Candidate cmd_ receipt identifier.
    pub id: PrefixedUlid,
    /// Injected instant for audit publication.
    pub occurred_at: UtcTimestamp,
    /// Authorized request.
    pub change: RoutingChange,
}

/// Read the current barrier for a routing scope.
pub struct CurrentRoute;

/// Find a frozen binding by its operation reference.
pub struct LookupIntent(pub String);

/// PostgreSQL routing journal on a host-owned store independent of ledger restore.
pub struct PgAuthorityRouter {
    store: PgStore,
}

impl PgAuthorityRouter {
    /// Bind the dedicated routing store. Route writes commit before dispatch returns.
    pub fn new(routing_store: PgStore) -> Self {
        Self {
            store: routing_store,
        }
    }
}

impl CommandBus<RoutingCommand> for PgAuthorityRouter {
    type Context = RoutingContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a RoutingContext,
        key: &'a str,
        request: RoutingCommand,
    ) -> PortFuture<'a, Self::Receipt> {
        Box::pin(async move {
            if !ctx.manage && !matches!(&request.change, RoutingChange::Reserve(_)) {
                return Err(ProblemCode::AuthDenied.into());
            }
            let mut tx = self
                .store
                .begin_routing(&ctx.scope, &ctx.namespace, true)
                .await
                .map_err(problem)?;
            let (command, key) = prepare(
                request.id,
                &[&ctx.scope.installation, &ctx.namespace],
                key,
                &request.change,
            )?;
            if let Some(replay) = claim(&mut tx, KIND, &key, &command).await? {
                tx.commit().await.map_err(problem)?;
                return Ok(replay);
            }
            let binding_id = with_prefix(command.id(), "bnd")?;
            let (class, body, written) = match request.change {
                RoutingChange::Initialize {
                    route,
                    inventory,
                    inventory_seal_ref,
                } => {
                    let route_id = with_prefix(command.id(), "rte")?;
                    initialize(&mut tx, &route_id, &route, &inventory, &inventory_seal_ref).await?;
                    let body =
                        serde_json::json!({"route": route, "inventorySealRef": inventory_seal_ref});
                    (
                        "platform.authority.initialized",
                        JsonObject::encode(&body)?,
                        true,
                    )
                }
                RoutingChange::Advance { expected, next } => {
                    let written = advance(&mut tx, &expected, &next).await?;
                    (
                        "platform.authority.advanced",
                        JsonObject::encode(&next)?,
                        written,
                    )
                }
                RoutingChange::Reserve(intent) => {
                    let row = lock_route(&mut tx).await?;
                    reserve(&mut tx, &row.id, &binding_id, &row.route, &intent, false).await?
                }
            };
            let publication = written.then_some((class, request.occurred_at));
            let receipt = record(&mut tx, &command, class, body, publication).await?;
            tx.commit().await.map_err(problem)?;
            Ok(receipt)
        })
    }
}

impl SemanticQuery<CurrentRoute> for PgAuthorityRouter {
    type Context = RoutingContext;
    type Output = Option<ExecutionRoute>;

    fn execute<'a>(
        &'a self,
        ctx: &'a RoutingContext,
        _: CurrentRoute,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_routing(&ctx.scope, &ctx.namespace, false)
                .await
                .map_err(problem)?;
            let route = sqlx::query_as::<_, (String, i64)>(
                "SELECT executor_ref, routing_epoch FROM billium_authority_route",
            )
            .fetch_optional(tx.conn())
            .await
            .map_err(unavailable)?
            .map(|(executor, epoch)| decode_route(executor, epoch))
            .transpose()?;
            tx.commit().await.map_err(problem)?;
            Ok(route)
        })
    }
}

impl SemanticQuery<LookupIntent> for PgAuthorityRouter {
    type Context = RoutingContext;
    type Output = Option<IntentBinding>;

    fn execute<'a>(
        &'a self,
        ctx: &'a RoutingContext,
        query: LookupIntent,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_routing(&ctx.scope, &ctx.namespace, false)
                .await
                .map_err(problem)?;
            if !valid_reference(&query.0) {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let binding = lookup(&mut tx, &query.0).await?;
            tx.commit().await.map_err(problem)?;
            Ok(binding)
        })
    }
}

struct RouteRow {
    id: String,
    route: ExecutionRoute,
    previous_executor: Option<String>,
}

fn decode_route(executor_ref: String, epoch: i64) -> Result<ExecutionRoute, ProblemCode> {
    Ok(ExecutionRoute {
        executor_ref,
        routing_epoch: DecimalId::new(epoch).map_err(|_| ProblemCode::LookupUnavailable)?,
    })
}

async fn lock_route(tx: &mut TenantTx) -> Result<RouteRow, ProblemCode> {
    let (id, executor, epoch, previous_executor) = sqlx::query_as(
        "SELECT id, executor_ref, routing_epoch, previous_executor_ref FROM billium_authority_route FOR UPDATE")
        .fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(CONFLICT)?;
    Ok(RouteRow {
        id,
        route: decode_route(executor, epoch)?,
        previous_executor,
    })
}

async fn initialize(
    tx: &mut TenantTx,
    id: &PrefixedUlid,
    route: &ExecutionRoute,
    inventory: &[SeedIntent],
    seal: &str,
) -> Result<(), ProblemCode> {
    route.validate()?;
    if !valid_reference(seal) {
        return Err(ProblemCode::RecoveryRequired);
    }
    let inserted = sqlx::query(
        "INSERT INTO billium_authority_route (id, executor_ref, routing_epoch) VALUES ($1,$2,$3)
        ON CONFLICT (tenant_id, installation_ref, seller_ref, environment, owner_namespace) DO NOTHING")
        .bind(id.as_str()).bind(&route.executor_ref).bind(route.routing_epoch.get())
        .execute(tx.conn()).await.map_err(unavailable)?.rows_affected();
    if inserted != 1 {
        return Err(CONFLICT);
    }
    for seed in inventory {
        reserve(tx, id.as_str(), &seed.id, route, &seed.binding, true).await?;
    }
    Ok(())
}

async fn advance(
    tx: &mut TenantTx,
    expected: &ExecutionRoute,
    next: &ExecutionRoute,
) -> Result<bool, ProblemCode> {
    let current = lock_route(tx).await?;
    expected.validate()?;
    next.validate()?;
    if !next.follows(expected) {
        return Err(CONFLICT);
    }
    if current.route == *next
        && current.previous_executor.as_deref() == Some(&expected.executor_ref)
    {
        return Ok(false);
    }
    if current.route != *expected {
        return Err(CONFLICT);
    }
    sqlx::query("UPDATE billium_authority_route SET executor_ref=$2,routing_epoch=$3,previous_executor_ref=$4 WHERE id=$1")
        .bind(&current.id).bind(&next.executor_ref).bind(next.routing_epoch.get()).bind(&expected.executor_ref)
        .execute(tx.conn()).await.map_err(unavailable)?;
    Ok(true)
}

async fn lookup(tx: &mut TenantTx, operation: &str) -> Result<Option<IntentBinding>, ProblemCode> {
    let document: Option<String> =
        sqlx::query_scalar("SELECT document FROM billium_intent_binding WHERE operation_ref=$1")
            .bind(operation)
            .fetch_optional(tx.conn())
            .await
            .map_err(unavailable)?;
    document
        .map(|doc| serde_json::from_str(&doc).map_err(|_| ProblemCode::LookupUnavailable))
        .transpose()
}

async fn reserve(
    tx: &mut TenantTx,
    route_id: &str,
    id: &PrefixedUlid,
    route: &ExecutionRoute,
    intent: &IntentBinding,
    importing: bool,
) -> Result<(&'static str, JsonObject, bool), ProblemCode> {
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT document FROM billium_intent_binding WHERE route_id=$1 AND source_context=$2
         AND business_intent_ref=$3 AND is_refund=$4",
    )
    .bind(route_id)
    .bind(&intent.source_context)
    .bind(&intent.business_intent_ref)
    .bind(intent.original_charge_ref.is_some())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    let document = JsonObject::encode(intent)?;
    let canonical = document.canonical()?;
    let class = "platform.authority.reserved";
    if let Some(stored) = existing {
        if !importing && stored == canonical {
            return Ok((class, document, false));
        }
        return Err(CONFLICT);
    }
    intent.validate()?;
    if id.prefix() != "bnd" {
        return Err(ProblemCode::ValidationInvalid);
    }
    if (importing && intent.route.routing_epoch > route.routing_epoch)
        || (intent.original_charge_ref.is_none() && !importing && intent.route != *route)
    {
        return Err(CONFLICT);
    }
    if let Some(charge) = &intent.original_charge_ref
        && !lookup(tx, charge)
            .await?
            .is_some_and(|original| intent.refunds(&original))
    {
        return Err(CONFLICT);
    }

    let inserted = sqlx::query(
        "INSERT INTO billium_intent_binding (id, route_id, document) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
        .bind(id.as_str()).bind(route_id).bind(canonical)
        .execute(tx.conn()).await.map_err(unavailable)?.rows_affected();
    if inserted != 1 {
        return Err(CONFLICT);
    }
    Ok((class, document, true))
}
