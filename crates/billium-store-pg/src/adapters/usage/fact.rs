use billium_core::ProblemCode;
use billium_platform::{FinancialCommand, ReceiptResult, valid_reference};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_usage::{
    AttributionSnapshot, FactDocument, FactIdentity, FactSchema, FactV2, ReadUsageFact,
    StoredUsageFact, SubmitUsage, UsageAttribution, UsageReceipt, digest, fact_receipt, normalize,
};

use super::super::{
    control_receipt::{record, with_prefix},
    query::problem,
    receipt::unavailable,
};
use super::{PgUsage, UsageContext};
use crate::{TenantScope, TenantTx};

const KIND: &str = "usage.fact_submit";
const ADMITTED: &str = "usage.fact_admitted";

impl<A: UsageAttribution<TenantScope>> CommandBus<SubmitUsage> for PgUsage<A> {
    type Context = UsageContext;
    type Receipt = UsageReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a UsageContext,
        _key: &'a str,
        command: SubmitUsage,
    ) -> PortFuture<'a, UsageReceipt> {
        Box::pin(async move {
            let claimant = FinancialCommand::new(command.id, &command.original)?;
            let id: FactIdentity = claimant.input().decode()?;
            ctx.authorize(&id.seller_ref, &id.source)?;
            if !valid_reference(&id.source) || !valid_reference(&id.fact_id) || id.revision < 1 {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            // Scope the shared receipt key by installation. Its unique index predates this namespace.
            let scope = &ctx.scope;
            let key = digest(
                &(&scope.installation, &id.source, &id.fact_id, id.revision),
                "digest",
            )?;
            let (mut tx, replay) = match self.claim(scope, KIND, &key, &claimant).await {
                Err(error)
                    if id.schema == FactSchema::V1
                        && error == ProblemCode::IdempotencyConflict.into() =>
                {
                    let body = fact_receipt(&id, &scope.environment, "conflict", "")?;
                    return Ok(UsageReceipt {
                        replayed: false,
                        body,
                    });
                }
                claim => claim?,
            };
            let receipt = if let Some(replay) = replay {
                replay
            } else {
                // Serialize revisions for one source fact, including the first absent row.
                let lineage = digest(&(scope.parts(), &id.source, &id.fact_id), "digest")?;
                sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 4202))")
                    .bind(lineage)
                    .execute(tx.conn())
                    .await
                    .map_err(unavailable)?;
                let input: FactDocument = claimant.input().decode()?;
                let prior = load(&mut tx, &id.source, &id.fact_id).await?;
                let evidence = self.attribution.resolve(scope, input.source_fact()).await?;
                let (fact, snapshot, normalized) = normalize(
                    input,
                    evidence,
                    prior.as_ref().map(|p| (&p.normalized, &p.snapshot)),
                    command.received_at,
                )?;
                let body = if id.schema == FactSchema::V2 {
                    claimant.input()
                } else {
                    &normalized
                };
                persist(
                    &mut tx,
                    &claimant,
                    &fact,
                    &snapshot,
                    &body.canonical()?,
                    &command.original,
                )
                .await?;
                let body = fact_receipt(&id, &scope.environment, "accepted", &fact.digest)?;
                record(
                    &mut tx,
                    &claimant,
                    ADMITTED,
                    body,
                    Some((ADMITTED, command.received_at)),
                )
                .await?
            };
            tx.commit().await.map_err(problem)?;
            let body = match receipt.result {
                ReceiptResult::Accepted { .. }
                    if receipt.replayed && id.schema == FactSchema::V1 =>
                {
                    fact_receipt(&id, &scope.environment, "duplicate", "")?
                }
                ReceiptResult::Accepted { body, .. } => body,
                ReceiptResult::Refused(error) => return Err(error.into()),
            };
            Ok(UsageReceipt {
                replayed: receipt.replayed,
                body,
            })
        })
    }
}

async fn persist(
    tx: &mut TenantTx,
    command: &FinancialCommand,
    fact: &FactV2,
    snapshot: &AttributionSnapshot,
    body: &str,
    original: &[u8],
) -> Result<(), ProblemCode> {
    let stream = &fact.billable_stream;
    let basis = &stream.commercial_basis_ref;
    sqlx::query(
        "INSERT INTO billium_usage_stream (id,commercial_basis_ref,mode,normalization_ref)
         VALUES ($1,$2,$3,$4)
         ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,commercial_basis_ref) DO NOTHING",
    )
    .bind(with_prefix(command.id(), "ust")?.as_str()).bind(basis)
    .bind(&stream.mode).bind(&stream.normalization_ref).execute(tx.conn()).await.map_err(unavailable)?;
    let matches: bool = sqlx::query_scalar(
        "SELECT mode=$2 AND normalization_ref=$3 FROM billium_usage_stream WHERE commercial_basis_ref=$1",
    )
    .bind(basis).bind(&stream.mode).bind(&stream.normalization_ref)
    .fetch_one(tx.conn()).await.map_err(unavailable)?;
    if !matches {
        return Err(ProblemCode::UsageConflict);
    }

    let snapshot = billium_platform::JsonObject::encode(snapshot)?.canonical()?;
    let quantity = fact.scaled_quantity()?.map(|value| value.to_string());
    sqlx::query(
        "INSERT INTO billium_usage_fact (id,receipt_id,source,fact_id,revision,original,body,attribution_snapshot,scaled_quantity)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9::text::numeric)",
    )
    .bind(with_prefix(command.id(), "usg")?.as_str()).bind(command.id().as_str())
    .bind(&fact.key.source).bind(&fact.key.fact_id).bind(fact.key.revision)
    .bind(original).bind(body).bind(snapshot).bind(quantity)
    .execute(tx.conn()).await.map_err(unavailable)?;
    Ok(())
}

async fn load(
    tx: &mut TenantTx,
    source: &str,
    fact_id: &str,
) -> Result<Option<StoredUsageFact>, ProblemCode> {
    let row = sqlx::query_as::<_, (Vec<u8>, String, String, Option<String>)>(
        "SELECT original,body,attribution_snapshot,scaled_quantity::text FROM billium_usage_fact
         WHERE source=$1 AND fact_id=$2 ORDER BY revision DESC LIMIT 1",
    )
    .bind(source)
    .bind(fact_id)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    row.map(|(original, body, snapshot, quantity)| {
        let FactDocument::V2(normalized) = super::decode(&body)? else {
            return Err(ProblemCode::LookupUnavailable);
        };
        Ok(StoredUsageFact {
            original,
            normalized: *normalized,
            scaled_quantity: quantity
                .map(|value| value.parse())
                .transpose()
                .map_err(|_| ProblemCode::LookupUnavailable)?,
            snapshot: super::decode(&snapshot)?,
        })
    })
    .transpose()
}

impl<A: UsageAttribution<TenantScope>> SemanticQuery<ReadUsageFact> for PgUsage<A> {
    type Context = TenantScope;
    type Output = Option<StoredUsageFact>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        query: ReadUsageFact,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let fact = load(&mut tx, &query.source, &query.fact_id).await?;
            tx.commit().await.map_err(problem)?;
            Ok(fact)
        })
    }
}
