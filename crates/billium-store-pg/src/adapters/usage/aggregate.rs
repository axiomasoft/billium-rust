use billium_core::ProblemCode;
use billium_platform::{CommandReceipt, JsonObject};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_usage::{
    AggregateSnapshot, CompletenessFrontier, FactDocument, FactV2, FreezeAggregate,
    FreezeAggregateInput, ReadAggregate, UsageAttribution, aggregate_content, digest,
};

use super::super::{
    control_receipt::{prepare, record, with_prefix},
    query::problem,
    receipt::unavailable,
};
use super::{PgUsage, UsageContext, decode};
use crate::{TenantScope, TenantTx};

const KIND: &str = "usage.aggregate.freeze.v1";
const FROZEN: &str = "usage.aggregate_frozen";

impl<A: UsageAttribution<TenantScope>> CommandBus<FreezeAggregate> for PgUsage<A> {
    type Context = UsageContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a UsageContext,
        key: &'a str,
        command: FreezeAggregate,
    ) -> PortFuture<'a, Self::Receipt> {
        Box::pin(async move {
            let scope = &ctx.scope;
            let (claimant, key) = prepare(command.id, &[&scope.installation], key, &command.input)?;
            let (mut tx, replay) = self.claim(scope, KIND, &key, &claimant).await?;
            if let Some(receipt) = replay {
                tx.commit().await.map_err(problem)?;
                return Ok(receipt);
            }
            let window = &command.input.window;
            let start = window.interval.start.inner().as_microsecond();
            let end = window.interval.end.inner().as_microsecond();
            let series = digest(
                &(
                    scope.parts(),
                    &window.metric_ref,
                    &window.metric_version,
                    &window.group,
                    start.to_string(),
                    end.to_string(),
                ),
                "digest",
            )?;
            lock_series(&mut tx, &series).await?;
            let previous = head(&mut tx, &series).await?;
            let (frontier, members) = capture(&mut tx, &command.input, start, end).await?;
            for source in &frontier.contract.required_sources {
                ctx.authorize(&scope.seller, source)?;
            }
            let input = command.input;
            let content = aggregate_content(
                &self.reducers,
                (&scope.seller, &scope.environment),
                input.window,
                input.policy,
                &frontier,
                &members,
            )?;
            let hash = digest(&content, "digest")?;
            let (snapshot, created) = match previous {
                Some(snapshot) if snapshot.snapshot_digest == hash => (snapshot, false),
                previous => {
                    let revision =
                        next_revision(previous.as_ref(), input.expected_head_digest.as_deref())?;
                    let snapshot = AggregateSnapshot {
                        snapshot_ref: with_prefix(claimant.id(), "agg")?,
                        snapshot_digest: hash,
                        snapshot_revision: revision.to_string(),
                        predecessor_digest: previous.map(|s| s.snapshot_digest),
                        content,
                        frontier,
                    };
                    sqlx::query(
                        "INSERT INTO billium_usage_aggregate
                         (id, series_digest, snapshot_revision, receipt_id, body)
                     VALUES ($1,$2,$3,$4,$5)",
                    )
                    .bind(snapshot.snapshot_ref.as_str())
                    .bind(series)
                    .bind(revision)
                    .bind(claimant.id().as_str())
                    .bind(JsonObject::encode(&snapshot)?.canonical()?)
                    .execute(tx.conn())
                    .await
                    .map_err(unavailable)?;
                    (snapshot, true)
                }
            };
            let receipt = record(
                &mut tx,
                &claimant,
                FROZEN,
                JsonObject::encode(&serde_json::json!({
                    "snapshotRef": snapshot.snapshot_ref,
                    "snapshotDigest": snapshot.snapshot_digest,
                    "snapshotRevision": snapshot.snapshot_revision,
                    "predecessorDigest": snapshot.predecessor_digest,
                }))?,
                created.then_some((FROZEN, command.received_at)),
            )
            .await?;
            tx.commit().await.map_err(problem)?;
            Ok(receipt)
        })
    }
}

fn next_revision(
    previous: Option<&AggregateSnapshot>,
    expected: Option<&str>,
) -> Result<i64, ProblemCode> {
    match previous {
        Some(snapshot) if snapshot.permits_replacement(expected) => snapshot
            .snapshot_revision
            .parse::<i64>()
            .ok()
            .and_then(|n| n.checked_add(1))
            .ok_or(ProblemCode::LookupUnavailable),
        None if expected.is_none() => Ok(1),
        _ => Err(ProblemCode::UsageConflict),
    }
}

pub(in crate::adapters) async fn lock_series(
    tx: &mut TenantTx,
    series: &str,
) -> Result<(), ProblemCode> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 4203))")
        .bind(series)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
    Ok(())
}

async fn head(tx: &mut TenantTx, series: &str) -> Result<Option<AggregateSnapshot>, ProblemCode> {
    let body: Option<String> = sqlx::query_scalar(
        "SELECT body FROM billium_usage_aggregate WHERE series_digest=$1
         ORDER BY snapshot_revision DESC LIMIT 1",
    )
    .bind(series)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    body.as_deref().map(decode).transpose()
}

async fn capture(
    tx: &mut TenantTx,
    input: &FreezeAggregateInput,
    start: i64,
    end: i64,
) -> Result<(CompletenessFrontier, Vec<FactV2>), ProblemCode> {
    // All candidate facts and source evidence come from one MVCC statement snapshot.
    let (contract, evidence, facts): (String, Vec<String>, Vec<String>) = sqlx::query_as(
        "SELECT c.body,
            ARRAY(SELECT e.body FROM billium_usage_source_completeness e
                  WHERE e.source_ref IN (SELECT jsonb_array_elements_text(c.body::jsonb->'requiredSources'))
                    AND (e.body::jsonb->>'rangeStartMicros')::bigint < $5
                    AND (e.body::jsonb->>'rangeEndMicros')::bigint > $6
                  ORDER BY e.source_ref, e.evidence_seq),
            ARRAY(SELECT DISTINCT ON (f.source,f.fact_id) f.body FROM billium_usage_fact f
                  WHERE f.body::jsonb->>'metricRef'=$3 AND f.body::jsonb->>'metricVersion'=$4
                    AND (f.body::jsonb->>'eventAt')::timestamptz < $7::text::timestamptz
                    AND ($8 OR (f.body::jsonb->>'eventAt')::timestamptz >= $9::text::timestamptz)
                  ORDER BY f.source,f.fact_id,f.revision DESC)
         FROM billium_usage_source_finality_contract c WHERE c.contract_ref=$1 AND c.version=$2",
    )
    .bind(&input.policy.contract_ref).bind(i64::from(input.policy.contract_version))
    .bind(&input.window.metric_ref).bind(&input.window.metric_version).bind(end).bind(start)
    .bind(input.window.interval.end.to_string())
    .bind(input.policy.gauge.is_some())
    .bind(input.window.interval.start.to_string())
    .fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::PolicyUnknown)?;
    let evidence = evidence
        .iter()
        .map(|s| decode(s))
        .collect::<Result<Vec<_>, _>>()?;
    let frontier = CompletenessFrontier {
        contract: decode(&contract)?,
        digest: digest(&evidence, "digest")?,
        evidence,
    };
    Ok((frontier, decode_facts(&facts)?))
}

fn decode_facts(bodies: &[String]) -> Result<Vec<FactV2>, ProblemCode> {
    bodies
        .iter()
        .map(|body| match decode(body)? {
            FactDocument::V2(fact) => Ok(*fact),
            FactDocument::V1(_) => Err(ProblemCode::LookupUnavailable),
        })
        .collect()
}

impl<A: UsageAttribution<TenantScope>> SemanticQuery<ReadAggregate> for PgUsage<A> {
    type Context = TenantScope;
    type Output = Option<AggregateSnapshot>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        query: ReadAggregate,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let row: Option<(String, Vec<String>)> = sqlx::query_as(
                "SELECT s.body,
                    ARRAY(SELECT f.body
                          FROM jsonb_to_recordset(s.body::jsonb->'content'->'members')
                               AS m(source text, \"factId\" text, revision bigint)
                          JOIN billium_usage_fact f
                            ON f.source=m.source AND f.fact_id=m.\"factId\" AND f.revision=m.revision)
                 FROM billium_usage_aggregate s WHERE s.id=$1",
            ).bind(query.snapshot_ref.as_str()).fetch_optional(tx.conn()).await.map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            let Some((body, facts)) = row else {
                return Ok(None);
            };
            let mut snapshot: AggregateSnapshot = decode(&body)?;
            let content_hash = digest(&snapshot.content, "digest")?;
            let replay = aggregate_content(
                &self.reducers,
                (&scope.seller, &scope.environment),
                snapshot.content.window,
                snapshot.content.policy,
                &snapshot.frontier,
                &decode_facts(&facts)?,
            )
            .map_err(|_| ProblemCode::LookupUnavailable)?;
            if content_hash != snapshot.snapshot_digest
                || digest(&replay, "digest")? != snapshot.snapshot_digest
            {
                return Err(ProblemCode::LookupUnavailable.into());
            }
            snapshot.content = replay;
            Ok(Some(snapshot))
        })
    }
}
