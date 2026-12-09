use billium_core::{ProblemCode, ProblemDetails};
use billium_import::{VerifiedCutover, WriterSession};
use billium_ports::{CommandBus, PortFuture};
use billium_store_pg::{PgStore, TenantScope, TenantTx};
use serde::Serialize;

pub(crate) struct CutoverBus(pub(crate) PgStore);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CutoverReceipt<'a> {
    phase: &'a str,
    plan_digest: &'a str,
    freeze_digest: &'a str,
    retirement_digest: Option<&'a str>,
    certificate_digest: Option<&'a str>,
}

impl CommandBus<VerifiedCutover> for CutoverBus {
    type Context = TenantScope;
    type Receipt = String;

    fn dispatch<'a>(
        &'a self,
        scope: &'a TenantScope,
        key: &'a str,
        evidence: VerifiedCutover,
    ) -> PortFuture<'a, String> {
        if key != evidence.plan_digest() {
            return Box::pin(async { Err(ProblemCode::IdempotencyConflict.into()) });
        }
        Box::pin(async move {
            let activation = evidence.activation();
            let receipt = CutoverReceipt {
                phase: if activation.is_some() {
                    "activate"
                } else {
                    "seal"
                },
                plan_digest: key,
                freeze_digest: evidence.freeze_digest(),
                retirement_digest: activation.map(|proof| proof.retirement_digest.as_str()),
                certificate_digest: activation.map(|proof| proof.certificate_digest.as_str()),
            };
            self.commit(
                scope,
                evidence.source(),
                evidence.target(),
                receipt,
                &evidence.expires_at().to_string(),
            )
            .await
        })
    }
}

impl CutoverBus {
    async fn commit(
        &self,
        scope: &TenantScope,
        source: &WriterSession,
        target: &WriterSession,
        receipt: CutoverReceipt<'_>,
        expiry: &str,
    ) -> Result<String, ProblemDetails> {
        let body = billium_platform::JsonObject::encode(&receipt)?.canonical()?;
        let mut tx = self.0.begin_cutover(scope).await.map_err(unavailable)?;

        // This takes an exclusive lock against the FOR SHARE held by admitted financial roots.
        let state: String = sqlx::query_scalar(
            "SELECT state FROM billium_financial_session WHERE epoch=$1 AND id=$2
             AND external_owner_session_ref=$3 AND deployment_generation=$4
             AND external_attachment_generation=$5 AND authority_epoch=$6 FOR UPDATE",
        )
        .bind(source.epoch)
        .bind(source.id.as_str())
        .bind(&source.owner_session_ref)
        .bind(source.deployment_generation)
        .bind(source.attachment_generation)
        .bind(source.authority_epoch)
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .ok_or(ProblemCode::RecoveryRequired)?;

        if let Some(recorded) = stored(&mut tx, source.epoch, receipt.phase).await? {
            if recorded != receipt.claims() {
                return Err(ProblemCode::IdempotencyConflict.into());
            }
        } else {
            let current: bool = sqlx::query_scalar(
                "SELECT coalesce(max(epoch) = $1, false) AND clock_timestamp() < $2::text::timestamptz
                 FROM billium_financial_session",
            )
            .bind(source.epoch).bind(expiry).fetch_one(tx.conn()).await.map_err(unavailable)?;
            if !current {
                return Err(ProblemCode::RecoveryRequired.into());
            }

            if let Some(certificate) = receipt.certificate_digest {
                let seal = stored(&mut tx, source.epoch, "seal").await?;
                if state != "sealed"
                    || seal
                        != Some((
                            receipt.plan_digest.into(),
                            receipt.freeze_digest.into(),
                            None,
                            None,
                        ))
                {
                    return Err(ProblemCode::RecoveryRequired.into());
                }
                activate(&mut tx, scope, target, certificate).await?;
            } else {
                if state != "active" {
                    return Err(ProblemCode::RecoveryRequired.into());
                }
                sqlx::query("UPDATE billium_financial_session SET state='sealed', sealed_at=clock_timestamp() WHERE epoch=$1")
                    .bind(source.epoch).execute(tx.conn()).await.map_err(unavailable)?;
            }
            sqlx::query(
                "INSERT INTO billium_authority_cutover
                 (source_epoch,phase,plan_digest,freeze_digest,retirement_digest,certificate_digest)
                 VALUES ($1,$2,$3,$4,$5,$6)",
            )
            .bind(source.epoch)
            .bind(receipt.phase)
            .bind(receipt.plan_digest)
            .bind(receipt.freeze_digest)
            .bind(receipt.retirement_digest)
            .bind(receipt.certificate_digest)
            .execute(tx.conn())
            .await
            .map_err(unavailable)?;
        }
        tx.commit().await.map_err(unavailable)?;
        Ok(body)
    }
}

type Claims = (String, String, Option<String>, Option<String>);

impl CutoverReceipt<'_> {
    fn claims(&self) -> Claims {
        (
            self.plan_digest.into(),
            self.freeze_digest.into(),
            self.retirement_digest.map(str::to_owned),
            self.certificate_digest.map(str::to_owned),
        )
    }
}

async fn stored(tx: &mut TenantTx, epoch: i64, phase: &str) -> Result<Option<Claims>, ProblemCode> {
    sqlx::query_as(
        "SELECT plan_digest,freeze_digest,retirement_digest,certificate_digest
         FROM billium_authority_cutover WHERE source_epoch=$1 AND phase=$2",
    )
    .bind(epoch)
    .bind(phase)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)
}

async fn activate(
    tx: &mut TenantTx,
    scope: &TenantScope,
    target: &WriterSession,
    certificate: &str,
) -> Result<(), ProblemCode> {
    let (tenant, installation, _, _) = scope.parts();
    sqlx::query(
        "INSERT INTO billium_financial_session (id,tenant_id,installation_ref,epoch,external_owner_session_ref,
          deployment_generation,external_attachment_generation,authority_epoch,state)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'recovery')",
    )
    .bind(target.id.as_str()).bind(tenant).bind(installation).bind(target.epoch)
    .bind(&target.owner_session_ref).bind(target.deployment_generation).bind(target.attachment_generation)
    .bind(target.authority_epoch).execute(tx.conn()).await.map_err(unavailable)?;
    sqlx::query("UPDATE billium_financial_session SET state='active', activation_certificate_ref=$2 WHERE epoch=$1")
        .bind(target.epoch).bind(certificate).execute(tx.conn()).await.map_err(unavailable)?;
    Ok(())
}

fn unavailable<E>(_error: E) -> ProblemCode {
    ProblemCode::LookupUnavailable
}
