use billium_platform::{CommandReceipt, FinancialCommand, JsonObject};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_usage::{
    CompletenessFrontier, ReadCompleteness, RecordUsageSource, SourceFinalityContract,
    SourceRecord, UsageAttribution, digest,
};

use super::super::{
    control_receipt::{record, with_prefix},
    query::problem,
    receipt::unavailable,
};
use super::{PgUsage, UsageContext, decode};
use crate::TenantScope;

impl<A: UsageAttribution<TenantScope>> CommandBus<RecordUsageSource> for PgUsage<A> {
    type Context = UsageContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a UsageContext,
        _key: &'a str,
        mut command: RecordUsageSource,
    ) -> PortFuture<'a, Self::Receipt> {
        Box::pin(async move {
            let installation = &ctx.scope.installation;
            let (kind, key, document) = match &mut command.record {
                SourceRecord::Completeness(evidence) => {
                    ctx.authorize(&ctx.scope.seller, &evidence.source_ref)?;
                    evidence.validate()?;
                    (
                        "usage.completeness.record.v1",
                        digest(
                            &(installation, &evidence.source_ref, evidence.evidence_seq),
                            "digest",
                        )?,
                        JsonObject::encode(evidence)?.canonical()?,
                    )
                }
                SourceRecord::Finality(contract) => {
                    for source in &contract.required_sources {
                        ctx.authorize(&ctx.scope.seller, source)?;
                    }
                    contract.validate()?;
                    (
                        "usage.finality.register",
                        digest(
                            &(installation, &contract.contract_ref, contract.version),
                            "digest",
                        )?,
                        JsonObject::encode(contract)?.canonical()?,
                    )
                }
            };
            let claimant = FinancialCommand::new(command.id, document.as_bytes())?;
            let (mut tx, replay) = self.claim(&ctx.scope, kind, &key, &claimant).await?;
            if let Some(receipt) = replay {
                tx.commit().await.map_err(problem)?;
                return Ok(receipt);
            }
            let (class, body) = match &command.record {
                SourceRecord::Completeness(evidence) => {
                    sqlx::query(
                        "INSERT INTO billium_usage_source_head (id,source_ref)
                         VALUES ($1,$2)
                         ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,source_ref)
                         DO UPDATE SET row_version=billium_usage_source_head.row_version+1",
                    )
                    .bind(with_prefix(claimant.id(), "ush")?.as_str())
                    .bind(&evidence.source_ref)
                    .execute(tx.conn())
                    .await
                    .map_err(unavailable)?;
                    sqlx::query(
                        "INSERT INTO billium_usage_source_completeness (id,source_ref,evidence_seq,body)
                         VALUES ($1,$2,$3,$4)",
                    )
                    .bind(with_prefix(claimant.id(), "usc")?.as_str()).bind(&evidence.source_ref)
                    .bind(evidence.evidence_seq).bind(document)
                    .execute(tx.conn()).await.map_err(unavailable)?;
                    (
                        "usage.completeness_recorded",
                        serde_json::json!({
                            "sourceRef": evidence.source_ref, "evidenceSeq": evidence.evidence_seq,
                            "evidenceDigest": evidence.evidence_digest,
                        }),
                    )
                }
                SourceRecord::Finality(contract) => {
                    sqlx::query(
                        "INSERT INTO billium_usage_source_finality_contract (id,contract_ref,version,body)
                         VALUES ($1,$2,$3,$4)",
                    )
                    .bind(with_prefix(claimant.id(), "usf")?.as_str()).bind(&contract.contract_ref)
                    .bind(i64::from(contract.version)).bind(document)
                    .execute(tx.conn()).await.map_err(unavailable)?;
                    (
                        "usage.finality_registered",
                        serde_json::json!({
                            "contractRef": contract.contract_ref, "version": contract.version,
                        }),
                    )
                }
            };
            let receipt = record(
                &mut tx,
                &claimant,
                class,
                JsonObject::encode(&body)?,
                Some((class, command.received_at)),
            )
            .await?;
            tx.commit().await.map_err(problem)?;
            Ok(receipt)
        })
    }
}

impl<A: UsageAttribution<TenantScope>> SemanticQuery<ReadCompleteness> for PgUsage<A> {
    type Context = TenantScope;
    type Output = Option<CompletenessFrontier>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        query: ReadCompleteness,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let body: Option<String> = sqlx::query_scalar(
                "SELECT body FROM billium_usage_source_finality_contract WHERE contract_ref=$1 AND version=$2",
            )
            .bind(query.contract_ref).bind(i64::from(query.version))
            .fetch_optional(tx.conn()).await.map_err(unavailable)?;
            let frontier = if let Some(body) = body {
                let contract: SourceFinalityContract = decode(&body)?;
                let rows: Vec<String> = sqlx::query_scalar(
                    "SELECT body FROM billium_usage_source_completeness
                     WHERE source_ref=ANY($1) ORDER BY source_ref COLLATE \"C\", evidence_seq",
                )
                .bind(&contract.required_sources)
                .fetch_all(tx.conn())
                .await
                .map_err(unavailable)?;
                let evidence = rows
                    .iter()
                    .map(|body| decode(body))
                    .collect::<Result<Vec<_>, _>>()?;
                Some(CompletenessFrontier {
                    contract,
                    digest: digest(&evidence, "digest")?,
                    evidence,
                })
            } else {
                None
            };
            tx.commit().await.map_err(problem)?;
            Ok(frontier)
        })
    }
}
