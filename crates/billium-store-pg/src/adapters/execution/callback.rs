use super::{ExecutionContext, PgExecution, applied, prepare, problem, unavailable, with_prefix};
use crate::adapters::{
    control_receipt::record, financial_runner::admit_modules, module_lifecycle::module_barrier,
    receipt::claim,
};
use crate::{PgFinancialRunner, TenantTx};
use billium_core::{Money, MoneyWire, ProblemCode, UtcTimestamp, scan_json_strict};
use billium_execution::{
    ArchivedCallback, ExecutionCommand, MerchantRevision, ReduceCallback, Reservation,
    VerifiedCharge,
};
use billium_ledger::{PaymentObservation, valid_digest};
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
    JsonObject, OperationClass, valid_reference,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use serde_json::{Value, json};

impl CommandBus<ExecutionCommand<ArchivedCallback>> for PgExecution {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        request: ExecutionCommand<ArchivedCallback>,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            let frame = request.input;
            let scope = [&ctx.financial.scope.installation[..], &ctx.namespace];
            let (cmd, key) = prepare(request.id, &scope, key, &frame)?;
            let mut tx = self
                .store
                .begin_write(&ctx.financial.scope)
                .await
                .map_err(problem)?;
            if let Some(replay) = claim(&mut tx, "execution.callback_custody", &key, &cmd).await? {
                tx.commit().await.map_err(problem)?;
                return Ok(replay);
            }
            module_barrier(&mut tx, false).await?;
            admit_modules(
                &mut tx,
                &["execution", "platform"],
                OperationClass::CallbackCustody,
            )
            .await?;
            if !valid_digest(&frame.payload_digest)
                || ![
                    &frame.merchant_revision_ref,
                    &frame.secure_payload_ref,
                    &frame.provider_event_id,
                ]
                .into_iter()
                .all(|s| valid_reference(s))
            {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let work = ReduceCallback {
                evidence_ref: with_prefix(cmd.id(), "evd")?,
            };
            let count = sqlx::query("INSERT INTO billium_execution_provider_evidence
                (id,namespace,revision_ref,provider_event_id,secure_payload_ref,payload_digest,received_at)
                SELECT $1,namespace,revision_ref,$4,$5,$6,$7::text::timestamptz FROM billium_execution_merchant_revision
                WHERE namespace=$2 AND revision_ref=$3")
                .bind(work.evidence_ref.as_str()).bind(&ctx.namespace).bind(frame.merchant_revision_ref)
                .bind(frame.provider_event_id).bind(frame.secure_payload_ref).bind(frame.payload_digest)
                .bind(request.at.to_string()).execute(tx.conn()).await.map_err(unavailable)?.rows_affected();
            if count != 1 {
                return Err(ProblemCode::ReferenceUnknown.into());
            }
            let receipt = record(
                &mut tx,
                &cmd,
                "custody_accepted",
                JsonObject::encode(&work)?,
                Some(("execution.callback.queued.v1", request.at)),
            )
            .await?;
            tx.commit().await.map_err(problem)?;
            Ok(receipt)
        })
    }
}

/// Read the immutable archived frame and the merchant that owned its route.
impl SemanticQuery<ReduceCallback> for PgExecution {
    type Context = ExecutionContext;
    type Output = (ArchivedCallback, MerchantRevision);
    fn execute<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        work: ReduceCallback,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_read(&ctx.financial.scope)
                .await
                .map_err(problem)?;
            let (merchant,event,archive,digest): (String,String,String,String) = sqlx::query_as(
                "SELECT m.body,e.provider_event_id,e.secure_payload_ref,e.payload_digest
                 FROM billium_execution_provider_evidence e JOIN billium_execution_merchant_revision m
                 USING (tenant_id,installation_ref,seller_ref,environment,namespace,revision_ref)
                 WHERE e.namespace=$1 AND e.id=$2")
                .bind(&ctx.namespace).bind(work.evidence_ref.as_str()).fetch_optional(tx.conn())
                .await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
            tx.commit().await.map_err(problem)?;
            let merchant: MerchantRevision = JsonObject::parse(merchant.as_bytes())?.decode()?;
            Ok((
                ArchivedCallback {
                    merchant_revision_ref: merchant.revision_ref.clone(),
                    provider_event_id: event,
                    secure_payload_ref: archive,
                    payload_digest: digest,
                },
                merchant,
            ))
        })
    }
}

struct Reduce<'a> {
    ctx: &'a ExecutionContext,
    frame: ArchivedCallback,
    verified: Result<VerifiedCharge, ProblemCode>,
    at: UtcTimestamp,
}

fn digest(value: &Value) -> Result<String, ProblemCode> {
    scan_json_strict(value.to_string().as_bytes())
        .and_then(|v| v.envelope_digest("contentDigest"))
        .map_err(|_| ProblemCode::ValidationInvalid)
}

fn partition_ref(
    scope: &crate::TenantScope,
    source: &str,
    lineage: &str,
    root_operation: &str,
) -> Result<String, ProblemCode> {
    let identity = json!({
        "schema": "billium.execution.observation-partition.v1",
        "installationRef": scope.installation,
        "sellerRef": scope.seller,
        "environment": scope.environment,
        "sourceAuthority": source,
        "sourceLineage": lineage,
        "rootOperationRef": root_operation
    });
    Ok(digest(&identity)?.replacen("sha256:", "execution-charge:", 1))
}

fn observation(
    reduce: &Reduce<'_>,
    root: &Reservation,
    effect: &VerifiedCharge,
    cmd: &FinancialCommand,
    work: &ReduceCallback,
) -> Result<JsonObject, ProblemCode> {
    let scope = &reduce.ctx.financial.scope;
    let token = reduce
        .ctx
        .financial
        .session
        .as_ref()
        .ok_or(ProblemCode::RecoveryRequired)?;
    if root.admission.owner_session_ref != token.owner_session_ref
        || root.admission.authority_epoch.get() != token.authority_epoch
    {
        return Err(ProblemCode::RecoveryRequired);
    }
    let source = &root.admission.merchant.route.executor_ref;
    let lineage = digest(&json!({"schema":"billium.execution.source-lineage.v1","installationRef":scope.installation,
        "ownerSessionRef":token.owner_session_ref,"deploymentGeneration":token.deployment_generation.to_string(),
        "attachmentGeneration":token.attachment_generation.to_string(),"authorityEpoch":token.authority_epoch.to_string(),
        "localSessionEpoch":token.epoch.to_string()}))?.replacen("sha256:","execution-lineage:",1);
    let partition = partition_ref(scope, source, &lineage, &root.intent.operation_ref)?;
    // A terminal immediate charge is the first and only revision of this root in this reducer.
    let amount = MoneyWire(effect.money);
    let mut body = json!({"schema":"payment.observation.v1","eventId":&cmd.id().as_str()[4..],
        "sourceAuthority":source,"sourceLineage":lineage,"partitionRef":partition,"sourceSequence":1,
        "installationRef":scope.installation,"environment":scope.environment,"sellerRef":scope.seller,
        "operationRef":effect.operation_ref,"businessIntentRef":root.intent.intent_ref,"operationRevision":1,
        "requested":MoneyWire(root.intent.money),"providerAccountRef":effect.merchant_account_ref,
        "operationKind":"charge","state":"succeeded","currency":effect.money.currency,
        "authorizedTotal":amount,"capturedTotal":amount,"refundedTotal":MoneyWire(Money::new(0,effect.money.currency)),
        "evidenceRef":work.evidence_ref,"observedAt":effect.observed_at,"recordedAt":reduce.at});
    body["contentDigest"] = digest(&body)?.into();
    let payload = JsonObject::encode(&body)?;
    PaymentObservation::decode(&payload.canonical()?)?;
    Ok(payload)
}

impl FinancialOperation<TenantTx> for Reduce<'_> {
    const KIND: &'static str = "execution.callback.reduce.v1";
    const MODULES: &'static [&'static str] = &["execution", "platform", "ledger"];
    const CLASS: OperationClass = OperationClass::ObservedFactRecording;

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let work: ReduceCallback = cmd.input().decode()?;
        let charge = self.verified.as_ref().map_err(|e| *e)?;
        let (attempt, root, outcome): (String, String, Option<String>) = sqlx::query_as(
            "SELECT a.id,r.body,a.outcome FROM billium_execution_attempt a JOIN billium_execution_reservation r
             ON r.id=a.reservation_ref WHERE a.namespace=$1 AND a.operation_ref=$2 AND a.action='execute'
             FOR UPDATE OF a")
            .bind(&self.ctx.namespace).bind(&charge.operation_ref).fetch_optional(tx.conn()).await
            .map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
        let root: Reservation = JsonObject::parse(root.as_bytes())?.decode()?;
        charge.validate(&self.frame, &root)?;
        if outcome.as_deref() == Some("declined") {
            return Err(ProblemCode::ObservationConflict.into());
        }
        let merchant = &root.admission.merchant;
        let payload = observation(self, &root, charge, cmd, &work)?;
        let created = sqlx::query("INSERT INTO billium_execution_cash_effect
            (id,namespace,driver_ref,account_ref,stable_effect_id,attempt_ref,evidence_ref,actual_minor,currency,observation)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT DO NOTHING")
            .bind(with_prefix(cmd.id(),"fct")?.as_str()).bind(&self.ctx.namespace).bind(&merchant.driver_ref)
            .bind(&merchant.account_ref).bind(&charge.stable_effect_id).bind(&attempt).bind(work.evidence_ref.as_str())
            .bind(charge.money.minor).bind(charge.money.currency.to_string()).bind(payload.canonical()?)
            .execute(tx.conn()).await.map_err(unavailable)?.rows_affected() == 1;
        let body = if created {
            sqlx::query("UPDATE billium_execution_attempt SET outcome='confirmed' WHERE id=$1 AND outcome IS NULL")
                .bind(&attempt).execute(tx.conn()).await.map_err(unavailable)?;
            payload
        } else {
            let original: String = sqlx::query_scalar(
                "SELECT observation FROM billium_execution_cash_effect
                WHERE attempt_ref=$1 AND stable_effect_id=$2 AND namespace=$3",
            )
            .bind(&attempt)
            .bind(&charge.stable_effect_id)
            .bind(&self.ctx.namespace)
            .fetch_optional(tx.conn())
            .await
            .map_err(unavailable)?
            .ok_or(ProblemCode::ObservationConflict)?;
            JsonObject::parse(original.as_bytes())?
        };
        Ok(applied(
            cmd,
            "payment.observation.v1",
            body,
            self.at,
            created,
        )?)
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

impl CommandBus<ExecutionCommand<ReduceCallback>> for PgExecution {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;
    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        request: ExecutionCommand<ReduceCallback>,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            let (cmd, key) = prepare(
                request.id,
                &[&ctx.financial.scope.installation, &ctx.namespace],
                key,
                &request.input,
            )?;
            let (frame, merchant) = self.execute(ctx, request.input).await?;
            let verified = match &self.verifier {
                Some(verifier) => verifier
                    .verify_charge(&ctx.financial, &ctx.namespace, &merchant, &frame)
                    .await
                    .map_err(|p| p.code()),
                None => Err(ProblemCode::RecoveryRequired),
            };
            PgFinancialRunner::new(
                self.store.clone(),
                Reduce {
                    ctx,
                    frame,
                    verified,
                    at: request.at,
                },
            )
            .dispatch(&ctx.financial, &key, cmd)
            .await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_root_and_source_select_the_donor_partition() -> Result<(), ProblemCode> {
        let scope =
            crate::TenantScope::new("ten_01J00000000000000000000000", "inst", "seller-a", "test")?;
        let lineage =
            "execution-lineage:714509dbb46c819a3030b2e939b8a7ae4a877474e478b944b4107be8cf802ff3";
        let root = partition_ref(&scope, "remote-billium", lineage, "root-a")?;
        assert_eq!(
            root,
            "execution-charge:5daa9257b398a1154201ca142d1ec6fc7913d56372d21bb58fffab1f2c6baa39"
        );
        assert_ne!(
            root,
            partition_ref(&scope, "remote-billium", lineage, "root-b")?
        );
        Ok(())
    }
}
