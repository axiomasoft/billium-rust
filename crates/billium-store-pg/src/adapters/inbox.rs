use billium_core::{PrefixedUlid, ProblemCode};
use billium_platform::{
    CustodyDisposition, CustodyHandler, CustodyResult, FinancialCommand, FinancialTransaction,
    InboxCommand, InboxEffect, JsonObject, Observation, ObservationGrant, ReceiptResult,
    valid_reference,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use sqlx::Row;
use sqlx::postgres::PgRow;

use super::{
    financial_runner::admit,
    publication::checked_destinations,
    query::problem,
    receipt::{claim, complete, unavailable},
};
use crate::{FinancialContext, PgStore, TenantTx};

/// Financial admission and verified observation provenance supplied by the host.
pub struct ObservationContext {
    /// Scope and adopted session.
    pub financial: FinancialContext,
    /// Stream selected by the authenticated caller.
    pub grant: ObservationGrant,
}

/// Inbox read operations under the same provenance as custody.
pub enum InboxQuery {
    /// Exact canonical bytes of a known inbox message.
    Message(PrefixedUlid),
    /// ID of the next contiguous delivery, if any.
    Next,
}

/// Production inbox with a handler bound to the same PostgreSQL transaction.
pub struct PgInbox<H> {
    pub(super) store: PgStore,
    handler: H,
    event_destinations: Vec<String>,
    pub(super) proof_digest: Option<String>,
}

impl<H> PgInbox<H> {
    /// Install the observation handler for this inbox.
    pub fn new(store: PgStore, handler: H) -> Self {
        Self {
            store,
            handler,
            event_destinations: Vec::new(),
            proof_digest: None,
        }
    }

    /// Register destinations for events appended by the observation handler.
    pub fn with_event_destinations(
        mut self,
        destinations: Vec<String>,
    ) -> Result<Self, ProblemCode> {
        self.event_destinations = checked_destinations(destinations)?;
        Ok(self)
    }
}

impl<H: CustodyHandler<TenantTx>> CommandBus<InboxCommand> for PgInbox<H> {
    type Context = ObservationContext;
    type Receipt = CustodyResult;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a ObservationContext,
        key: &'a str,
        command: InboxCommand,
    ) -> PortFuture<'a, CustodyResult> {
        Box::pin(async move {
            let id = PrefixedUlid::parse_with_prefix("ibx", key)
                .map_err(|_| ProblemCode::ValidationInvalid)?;
            let grant = &ctx.grant;
            let scope = grant.key()?;
            let coordinates = &ctx.financial.scope;
            let mut tx = self
                .store
                .begin_observation(coordinates, &scope, true)
                .await
                .map_err(problem)?;
            let observation = match &command {
                InboxCommand::Receive {
                    partition_id,
                    bytes,
                    ..
                } => {
                    let observation = open(ctx, bytes)?;
                    if partition_id.prefix() != "prt" {
                        return Err(ProblemCode::ValidationInvalid.into());
                    }
                    sqlx::query(
                        "INSERT INTO billium_feed_partition (id,channel,source_authority,source_lineage,partition_ref)
                         VALUES ($1,$2,$3,$4,$5)
                         ON CONFLICT (tenant_id, installation_ref, seller_ref, environment, channel, source_authority, partition_ref) DO NOTHING",
                    ).bind(partition_id.as_str()).bind(&grant.channel).bind(&grant.source)
                        .bind(&grant.lineage).bind(&grant.partition).execute(tx.conn()).await.map_err(unavailable)?;
                    Some(observation)
                }
                _ => None,
            };
            let partition: PgRow =
                sqlx::query("SELECT id, accounted_sequence FROM billium_feed_partition FOR UPDATE")
                    .fetch_optional(tx.conn())
                    .await
                    .map_err(unavailable)?
                    .ok_or(ProblemCode::ReferenceUnknown)?;
            let partition_id: &str = partition.try_get("id").map_err(unavailable)?;
            let accounted: i64 = partition
                .try_get("accounted_sequence")
                .map_err(unavailable)?;
            let (row, advance, application_id) = match (command, observation) {
                (InboxCommand::Receive { bytes, application_id, .. }, Some(input)) => {
                    let (row, disposition) = receive(&mut tx, &id, partition_id, grant, &input, &bytes, self.proof_digest.as_deref()).await?;
                    if disposition != CustodyDisposition::Received || application_id.is_none()
                        || input.source_sequence != accounted + 1
                        || row.try_get::<&str, _>("status").map_err(unavailable)? != "parked_gap"
                    {
                        let result = receipt(&row, disposition)?;
                        tx.commit().await.map_err(problem)?;
                        return Ok(result);
                    }
                    (Some(row), true, application_id)
                }
                (InboxCommand::Drain(application_id), _) => (
                    sqlx::query(
                        "SELECT * FROM billium_inbox_message
                         WHERE id = $1 AND partition_id = $2 AND source_sequence = $3 AND status = 'parked_gap'",
                    ).bind(id.as_str()).bind(partition_id).bind(accounted + 1)
                        .fetch_optional(tx.conn()).await.map_err(unavailable)?,
                    true,
                    Some(application_id),
                ),
                (InboxCommand::Retry { application_id, now }, _) => (
                    sqlx::query(
                        "SELECT * FROM billium_inbox_message m
                         WHERE m.id = $1 AND m.partition_id = $2 AND m.status = 'parked_dependency'
                           AND m.retry_at <= $3::text::timestamptz AND NOT EXISTS (
                               SELECT FROM billium_inbox_message p WHERE p.partition_id = m.partition_id
                                 AND p.operation_ref = m.operation_ref AND p.operation_revision < m.operation_revision
                                 AND p.status = 'parked_dependency')",
                    ).bind(id.as_str()).bind(partition_id).bind(now.to_string())
                        .fetch_optional(tx.conn()).await.map_err(unavailable)?,
                    false,
                    Some(application_id),
                ),
                _ => return Err(ProblemCode::ValidationInvalid.into()),
            };
            let Some(row) = row else {
                return Ok(CustodyResult {
                    disposition: CustodyDisposition::Idle,
                    id: None,
                    status: None,
                    result_ref: None,
                });
            };

            let mut modules = H::MODULES.to_vec();
            if !modules.contains(&"platform") {
                modules.push("platform");
            }
            let epoch = admit(
                &mut tx,
                &ctx.financial,
                &modules,
                billium_platform::OperationClass::ObservedFactRecording,
            )
            .await?;
            let bytes: &str = row.try_get("payload").map_err(unavailable)?;
            let input = open(ctx, bytes)?;
            let command = FinancialCommand::new(
                application_id.ok_or(ProblemCode::ValidationInvalid)?,
                bytes.as_bytes(),
            )?;
            tx.begin_body().await?;
            if claim(&mut tx, "platform.observation_apply", id.as_str(), &command)
                .await?
                .is_some()
            {
                return Err(ProblemCode::IdempotencyConflict.into());
            }
            tx.event_destinations.clone_from(&self.event_destinations);
            let effect = self
                .handler
                .apply(&mut tx, command.id(), &input, bytes)
                .await?;
            let prior_attempts: i32 = row.try_get("attempts").map_err(unavailable)?;
            let (status, result_ref, retry_at) = match effect {
                InboxEffect::Applied(reference) if valid_reference(&reference) => {
                    let body = serde_json::json!({"receiptRef": reference});
                    let result = ReceiptResult::Accepted {
                        class: "ledger.observation_custody.v1".into(),
                        body: JsonObject::parse(body.to_string().as_bytes())?,
                    };
                    complete(&mut tx, &command, &result, Some(epoch)).await?;
                    ("applied", Some(reference), None)
                }
                InboxEffect::Applied(_) => return Err(ProblemCode::ValidationInvalid.into()),
                InboxEffect::ParkedDependency(at) if prior_attempts < 9 => {
                    tx.discard_body().await?;
                    ("parked_dependency", None, Some(at.to_string()))
                }
                _ => {
                    tx.discard_body().await?;
                    ("quarantined", None, None)
                }
            };
            let settled = sqlx::query(
                "UPDATE billium_inbox_message SET status = $2, result_ref = $3,
                    retry_at = $4::text::timestamptz, attempts = attempts + 1 WHERE id = $1 RETURNING *",
            ).bind(id.as_str()).bind(status).bind(result_ref).bind(retry_at)
                .fetch_one(tx.conn()).await.map_err(unavailable)?;
            if advance {
                sqlx::query(
                    "UPDATE billium_feed_partition SET accounted_sequence = $2 WHERE id = $1",
                )
                .bind(partition_id)
                .bind(input.source_sequence)
                .execute(tx.conn())
                .await
                .map_err(unavailable)?;
            }
            let result = receipt(&settled, CustodyDisposition::Received)?;
            tx.commit().await.map_err(problem)?;
            Ok(result)
        })
    }
}

fn open(ctx: &ObservationContext, bytes: &str) -> Result<Observation, ProblemCode> {
    let scope = &ctx.financial.scope;
    Observation::open(
        bytes,
        &ctx.grant,
        (&scope.installation, &scope.seller, &scope.environment),
    )
}

fn receipt(row: &PgRow, disposition: CustodyDisposition) -> Result<CustodyResult, ProblemCode> {
    Ok(CustodyResult {
        disposition,
        id: Some(
            PrefixedUlid::parse(row.try_get("id").map_err(unavailable)?)
                .map_err(|_| ProblemCode::LookupUnavailable)?,
        ),
        status: Some(row.try_get("status").map_err(unavailable)?),
        result_ref: row.try_get("result_ref").map_err(unavailable)?,
    })
}

async fn receive(
    tx: &mut TenantTx,
    id: &PrefixedUlid,
    partition: &str,
    grant: &ObservationGrant,
    input: &Observation,
    bytes: &str,
    proof_digest: Option<&str>,
) -> Result<(PgRow, CustodyDisposition), ProblemCode> {
    let inserted = sqlx::query(
        "INSERT INTO billium_inbox_message
         (id, partition_id, channel, source_authority, source_lineage, external_event_id,
          source_sequence, operation_ref, operation_revision, content_digest, payload, proof_digest, status)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12, CASE WHEN EXISTS (
             SELECT FROM billium_inbox_message WHERE partition_id = $2 AND source_sequence = $7
               AND (status <> 'quarantined' OR attempts > 0)
         ) THEN 'quarantined' ELSE 'parked_gap' END
         ON CONFLICT (tenant_id, installation_ref, seller_ref, environment, channel, source_authority,
                      source_lineage, external_event_id) DO NOTHING RETURNING *",
    ).bind(id.as_str()).bind(partition).bind(&grant.channel).bind(&grant.source).bind(&grant.lineage)
        .bind(&input.event_id).bind(input.source_sequence).bind(&input.operation_ref).bind(input.operation_revision)
        .bind(&input.content_digest).bind(bytes).bind(proof_digest).fetch_optional(tx.conn()).await.map_err(unavailable)?;
    if let Some(row) = inserted {
        sqlx::query(
            "WITH RECURSIVE contiguous(seq) AS (
                SELECT custody_sequence FROM billium_feed_partition WHERE id = $1
                UNION ALL
                SELECT m.source_sequence FROM contiguous c JOIN billium_inbox_message m
                  ON m.partition_id = $1 AND m.source_sequence = c.seq + 1
                 AND (m.status <> 'quarantined' OR m.attempts > 0)
             )
             UPDATE billium_feed_partition SET custody_sequence = (SELECT max(seq) FROM contiguous) WHERE id = $1",
        ).bind(partition).execute(tx.conn()).await.map_err(unavailable)?;
        return Ok((row, CustodyDisposition::Received));
    }
    let prior = sqlx::query("SELECT * FROM billium_inbox_message WHERE external_event_id = $1")
        .bind(&input.event_id)
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .ok_or(ProblemCode::AuthDenied)?;
    if prior
        .try_get::<&str, _>("content_digest")
        .map_err(unavailable)?
        == input.content_digest
    {
        return Ok((prior, CustodyDisposition::Duplicate));
    }
    sqlx::query(
        "INSERT INTO billium_inbox_conflict (inbox_id, conflicting_digest, payload) VALUES ($1,$2,$3)
         ON CONFLICT (inbox_id, conflicting_digest) DO NOTHING",
    ).bind(prior.try_get::<&str, _>("id").map_err(unavailable)?).bind(&input.content_digest)
        .bind(bytes).execute(tx.conn()).await.map_err(unavailable)?;
    Ok((prior, CustodyDisposition::Conflict))
}

impl<H: Send + Sync> SemanticQuery<InboxQuery> for PgInbox<H> {
    type Context = ObservationContext;
    type Output = Option<String>;

    fn execute<'a>(
        &'a self,
        ctx: &'a ObservationContext,
        query: InboxQuery,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let scope = ctx.grant.key()?;
            let mut tx = self
                .store
                .begin_observation(&ctx.financial.scope, &scope, false)
                .await
                .map_err(problem)?;
            let row = match query {
                InboxQuery::Message(id) => sqlx::query_scalar("SELECT payload FROM billium_inbox_message WHERE id = $1")
                    .bind(id.as_str()).fetch_optional(tx.conn()).await,
                InboxQuery::Next => sqlx::query_scalar(
                    // The successor sequence is computed in a materialized CTE so the join compares
                    // two plain bigint columns. Under FORCE RLS a qual containing the non-leakproof
                    // int8pl (`accounted_sequence + 1`) cannot be an index condition, which made this
                    // lookup scan the whole inbox on every drain.
                    "WITH next AS MATERIALIZED (SELECT id, accounted_sequence + 1 AS seq FROM billium_feed_partition
                         WHERE accounted_sequence < 9223372036854775807)
                     SELECT m.id FROM next n JOIN billium_inbox_message m ON m.partition_id = n.id
                     WHERE m.source_sequence = n.seq AND m.status = 'parked_gap'",
                ).fetch_optional(tx.conn()).await,
            }.map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(row)
        })
    }
}
