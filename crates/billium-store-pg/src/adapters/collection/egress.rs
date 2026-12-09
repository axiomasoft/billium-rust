use billium_collection::{
    CollectionAuthorization, ConsentBinding, HostConsentAuthority, OriginalRefundRoute,
    ReadCollectionBinding, ReadOriginalRefundRoute, SOURCE_CONTEXT,
};
use billium_core::{PrefixedUlid, ProblemCode, ProblemDetails, UtcTimestamp, scan_json_strict};
use billium_execution::{PaymentAction, PaymentAttempt, PaymentIntent, Reservation};
use billium_platform::{FinancialCommand, JsonObject, OperationClass};
use billium_ports::{PortFuture, SemanticQuery};

use super::{
    super::{
        control_receipt::with_prefix, execution::ExecutionContext, financial_runner::admit,
        query::problem,
    },
    Host, MODULES, PgCollection, TenantTx,
    authority::{active_binding, collectible_balance},
    consent::read_binding,
    host_authority, transaction_time, unavailable,
};
use crate::PgStore;

async fn authorization(
    tx: &mut TenantTx,
    ctx: &ExecutionContext,
    intent: &PaymentIntent,
) -> Result<CollectionAuthorization, ProblemCode> {
    let body: String = sqlx::query_scalar(
        "SELECT body FROM billium_collection_authorization WHERE namespace=$1 AND intent_ref=$2",
    )
    .bind(&ctx.namespace)
    .bind(&intent.intent_ref)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::OperationFinancialHold)?;
    let auth: CollectionAuthorization = JsonObject::parse(body.as_bytes())?.decode()?;
    if &auth.intent != intent {
        return Err(ProblemCode::OperationFinancialHold);
    }
    Ok(auth)
}

async fn check_charge(
    tx: &mut TenantTx,
    ctx: &ExecutionContext,
    auth: &CollectionAuthorization,
    host: Option<&HostConsentAuthority>,
) -> Result<(), ProblemCode> {
    let (binding, guard) = active_binding(tx, &ctx.namespace, &auth.key, host).await?;
    if guard.revision != auth.guard_revision.get()
        || ctx.financial.session.as_ref().map(|session| session.epoch)
            != Some(auth.session_epoch.get())
    {
        return Err(ProblemCode::OperationFinancialHold);
    }
    let now = transaction_time(tx).await?;
    let amount = auth.intent.money;
    if collectible_balance(tx, &binding, &auth.obligation_ref, amount, now).await? < amount.minor {
        return Err(ProblemCode::OperationFinancialHold);
    }
    binding.permits(auth.purpose, amount, 0, now)
}

pub(in crate::adapters) async fn record_route(
    tx: &mut TenantTx,
    ctx: &ExecutionContext,
    cmd: &FinancialCommand,
    reservation: &Reservation,
) -> Result<(), ProblemCode> {
    let auth = authorization(tx, ctx, &reservation.intent).await?;
    check_charge(tx, ctx, &auth, None).await?;
    let route = OriginalRefundRoute {
        reservation_ref: reservation.reservation_ref.clone(),
        authorization_ref: auth.id,
        merchant: reservation.admission.merchant.clone(),
    };
    sqlx::query(
        "INSERT INTO billium_collection_refund_route (id,namespace,reservation_ref,authorization_ref,body)
         VALUES ($1,$2,$3,$4,$5)",
    ).bind(with_prefix(cmd.id(), "rfr")?.as_str()).bind(&ctx.namespace)
        .bind(route.reservation_ref.as_str()).bind(route.authorization_ref.as_str())
        .bind(JsonObject::encode(&route)?.canonical()?).execute(tx.conn()).await.map_err(unavailable)?;
    Ok(())
}

async fn refund_route(
    tx: &mut TenantTx,
    ctx: &ExecutionContext,
    reservation: &PrefixedUlid,
) -> Result<OriginalRefundRoute, ProblemCode> {
    let body: String = sqlx::query_scalar(
        "SELECT body FROM billium_collection_refund_route WHERE namespace=$1 AND reservation_ref=$2",
    ).bind(&ctx.namespace).bind(reservation.as_str())
        .fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
    JsonObject::parse(body.as_bytes())?.decode()
}

fn digest(attempt: &PaymentAttempt) -> Result<String, ProblemCode> {
    scan_json_strict(JsonObject::encode(attempt)?.canonical()?.as_bytes())
        .and_then(|v| v.envelope_digest("digest"))
        .map_err(|_| ProblemCode::ValidationInvalid)
}

pub(in crate::adapters) async fn record_permit(
    tx: &mut TenantTx,
    ctx: &ExecutionContext,
    cmd: &FinancialCommand,
    attempt: &PaymentAttempt,
) -> Result<bool, ProblemCode> {
    let route = refund_route(tx, ctx, &attempt.reservation.reservation_ref).await?;
    if route.merchant != attempt.reservation.admission.merchant {
        return Err(ProblemCode::OperationFinancialHold);
    }
    match attempt.operation.action {
        PaymentAction::Cancel | PaymentAction::Refund => return Ok(false),
        PaymentAction::Execute => {}
        _ => return Err(ProblemCode::CapabilityUnsupported),
    }
    let auth = authorization(tx, ctx, &attempt.reservation.intent).await?;
    if auth.id != route.authorization_ref {
        return Err(ProblemCode::OperationFinancialHold);
    }
    check_charge(tx, ctx, &auth, None).await?;
    sqlx::query(
        "INSERT INTO billium_collection_dispatch_permit (id,namespace,attempt_ref,authorization_ref,request_digest)
         VALUES ($1,$2,$3,$4,$5)",
    ).bind(with_prefix(cmd.id(), "prm")?.as_str()).bind(&ctx.namespace).bind(attempt.attempt_ref.as_str())
        .bind(auth.id.as_str()).bind(digest(attempt)?)
        .execute(tx.conn()).await.map_err(unavailable)?;
    Ok(true)
}

pub(in crate::adapters) async fn verify_egress(
    store: &PgStore,
    host: Option<&Host>,
    ctx: &ExecutionContext,
    attempt: &PaymentAttempt,
    expires_at: Option<UtcTimestamp>,
) -> Result<(), ProblemDetails> {
    if attempt.reservation.intent.source_context != SOURCE_CONTEXT
        || attempt.operation.action != PaymentAction::Execute
    {
        return Ok(());
    }
    let expires_at = expires_at.ok_or(ProblemCode::RecoveryRequired)?;
    let mut read = store
        .begin_read(&ctx.financial.scope)
        .await
        .map_err(problem)?;
    let auth = authorization(&mut read, ctx, &attempt.reservation.intent).await?;
    read.commit().await.map_err(problem)?;
    let host = host_authority(host, ctx, &auth.key).await?;

    let mut tx = store
        .begin_write(&ctx.financial.scope)
        .await
        .map_err(problem)?;
    admit(
        &mut tx,
        &ctx.financial,
        MODULES,
        OperationClass::FrozenIntentCompletion,
    )
    .await?;
    check_charge(&mut tx, ctx, &auth, Some(&host)).await?;
    let current: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM billium_collection_dispatch_permit p
         JOIN billium_execution_attempt e ON e.id=p.attempt_ref
         WHERE p.attempt_ref=$1 AND p.authorization_ref=$2 AND p.request_digest=$3
           AND e.namespace=$4 AND e.outcome IS NULL AND clock_timestamp() < $5::text::timestamptz)",
    )
    .bind(attempt.attempt_ref.as_str())
    .bind(auth.id.as_str())
    .bind(digest(attempt)?)
    .bind(&ctx.namespace)
    .bind(expires_at.to_string())
    .fetch_one(tx.conn())
    .await
    .map_err(unavailable)?;
    if !current {
        return Err(ProblemCode::OperationFinancialHold.into());
    }
    // Guard lock orders revocation against this egress decision. Provider I/O is outside TenantTx.
    tx.commit().await.map_err(problem)
}

impl SemanticQuery<ReadOriginalRefundRoute> for PgCollection {
    type Context = ExecutionContext;
    type Output = OriginalRefundRoute;

    fn execute<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        query: ReadOriginalRefundRoute,
    ) -> PortFuture<'a, OriginalRefundRoute> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_read(&ctx.financial.scope)
                .await
                .map_err(problem)?;
            let route = refund_route(&mut tx, ctx, &query.0).await?;
            tx.commit().await.map_err(problem)?;
            Ok(route)
        })
    }
}

impl SemanticQuery<ReadCollectionBinding> for PgCollection {
    type Context = ExecutionContext;
    type Output = ConsentBinding;

    fn execute<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        query: ReadCollectionBinding,
    ) -> PortFuture<'a, ConsentBinding> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_read(&ctx.financial.scope)
                .await
                .map_err(problem)?;
            let route = refund_route(&mut tx, ctx, &query.0).await?;
            let body: String = sqlx::query_scalar(
                "SELECT body FROM billium_collection_authorization WHERE id=$1 AND namespace=$2",
            )
            .bind(route.authorization_ref.as_str())
            .bind(&ctx.namespace)
            .fetch_one(tx.conn())
            .await
            .map_err(unavailable)?;
            let auth: CollectionAuthorization = JsonObject::parse(body.as_bytes())?.decode()?;
            let binding = read_binding(
                &mut tx,
                &ctx.namespace,
                &auth.key.consent_ref,
                auth.key.consent_version.get(),
            )
            .await?;
            tx.commit().await.map_err(problem)?;
            Ok(binding)
        })
    }
}
