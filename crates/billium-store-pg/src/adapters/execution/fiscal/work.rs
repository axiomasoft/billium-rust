use super::*;
use billium_core::UtcTimestamp;
use billium_execution::{FiscalOutcome, FiscalWork, RunFiscal};
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
    OperationClass, ReceiptResult, valid_reference,
};
use billium_ports::CommandBus;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Claim {
    work: Option<FiscalIntentView>,
    egress: bool,
}

struct Start<'a> {
    ctx: &'a ExecutionContext,
    driver: &'a dyn FiscalDriver<FinancialContext>,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for Start<'_> {
    const KIND: &'static str = "execution.fiscal.work.v1";
    const MODULES: &'static [&'static str] = MODULES;
    const CLASS: OperationClass = OperationClass::UnknownResolution;

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let namespace = &self.ctx.namespace;
        let work: FiscalWork = cmd.input().decode()?;
        let (mut current, callback) = match &work {
            FiscalWork::Register(id) => (read(tx, namespace, id, true).await?, false),
            FiscalWork::Callback {
                intent_ref,
                archive_ref,
            } => {
                if !valid_reference(archive_ref) {
                    return Err(ProblemCode::ValidationInvalid.into());
                }
                (read(tx, namespace, intent_ref, true).await?, true)
            }
            FiscalWork::LookupDue => {
                let row = sqlx::query_as(
                    "SELECT body,outcome FROM billium_fiscal_intent
                     WHERE namespace=$1 AND state IN ('submitted','unknown') AND next_lookup_at <= $2::text::timestamptz
                     ORDER BY next_lookup_at,id LIMIT 1 FOR UPDATE SKIP LOCKED",
                ).bind(namespace).bind(self.at.to_string())
                 .fetch_optional(tx.conn()).await.map_err(unavailable)?;
                (row.map(view).transpose()?, false)
            }
        };
        if current.is_none() && !matches!(work, FiscalWork::LookupDue) {
            return Err(ProblemCode::ReferenceUnknown.into());
        }
        let mut egress = false;
        if let Some(record) = &mut current {
            let register = matches!(work, FiscalWork::Register(_));
            egress = match work {
                FiscalWork::Register(_) => record.outcome == FiscalOutcome::Prepared,
                FiscalWork::LookupDue => true,
                FiscalWork::Callback { .. } => record.outcome != FiscalOutcome::Prepared,
            };
            if egress {
                if !self.driver.supports(
                    &record.intent.policy.route,
                    record.intent.correction_revision > 0,
                ) {
                    return Err(ProblemCode::CapabilityUnsupported.into());
                }
                if register {
                    crate::adapters::financial_runner::admit_modules(
                        tx,
                        MODULES,
                        OperationClass::FrozenIntentCompletion,
                    )
                    .await?;
                    record.outcome = FiscalOutcome::Submitted;
                }
                if !callback {
                    sqlx::query(
                        "UPDATE billium_fiscal_intent SET outcome=$1,claim_ref=$2,
                        next_lookup_at=$3::text::timestamptz + interval '60 seconds'
                        WHERE id=$4 AND namespace=$5",
                    )
                    .bind(JsonObject::encode(&record.outcome)?.canonical()?)
                    .bind(cmd.id().as_str())
                    .bind(self.at.to_string())
                    .bind(record.intent.id.as_str())
                    .bind(namespace)
                    .execute(tx.conn())
                    .await
                    .map_err(unavailable)?;
                }
            }
        }
        Ok(applied(
            cmd,
            "execution.fiscal_work_claimed",
            JsonObject::encode(&Claim {
                work: current,
                egress,
            })?,
            self.at,
            egress && !callback,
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

#[derive(Serialize)]
struct Report {
    intent_ref: PrefixedUlid,
    claim_ref: PrefixedUlid,
    kind: &'static str,
    archive_ref: Option<String>,
    outcome: FiscalOutcome,
}

struct Finish<'a> {
    ctx: &'a ExecutionContext,
    report: &'a Report,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for Finish<'_> {
    const KIND: &'static str = "execution.fiscal.record.v1";
    const MODULES: &'static [&'static str] = MODULES;
    const CLASS: OperationClass = OperationClass::UnknownResolution;

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let report = self.report;
        let namespace = &self.ctx.namespace;
        let mut record = read(tx, namespace, &report.intent_ref, true)
            .await?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        let evidence = JsonObject::encode(report)?;
        let changed = sqlx::query("INSERT INTO billium_fiscal_evidence
            (id,namespace,intent_ref,evidence_kind,archive_ref,recorded_at,body)
            VALUES ($1,$2,$3,$4,$5,$6::text::timestamptz,$7)
            ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,namespace,intent_ref,archive_ref) DO NOTHING")
            .bind(with_prefix(cmd.id(), "fev")?.as_str()).bind(namespace).bind(report.intent_ref.as_str())
            .bind(report.kind).bind(&report.archive_ref).bind(self.at.to_string()).bind(evidence.canonical()?)
            .execute(tx.conn()).await.map_err(unavailable)?.rows_affected() == 1;
        if changed && !record.outcome.terminal() {
            let candidate = match report.outcome {
                FiscalOutcome::Submitted if record.outcome == FiscalOutcome::Unknown => {
                    &record.outcome
                }
                _ => &report.outcome,
            };
            let terminal = candidate.terminal();
            let update = sqlx::query("UPDATE billium_fiscal_intent SET outcome=$1,claim_ref=NULL,
                next_lookup_at=CASE WHEN $2 THEN NULL ELSE $3::text::timestamptz + interval '60 seconds' END
                WHERE id=$4 AND namespace=$5 AND ($2 OR claim_ref=$6)")
                .bind(JsonObject::encode(candidate)?.canonical()?).bind(terminal).bind(self.at.to_string())
                .bind(report.intent_ref.as_str()).bind(namespace).bind(report.claim_ref.as_str())
                .execute(tx.conn()).await.map_err(unavailable)?.rows_affected() == 1;
            if update {
                record.outcome = candidate.clone();
            }
        }
        Ok(applied(
            cmd,
            "execution.fiscal_outcome_recorded",
            JsonObject::encode(&record)?,
            self.at,
            changed,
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

impl CommandBus<RunFiscal> for PgFiscal {
    type Context = ExecutionContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        key: &'a str,
        request: RunFiscal,
    ) -> PortFuture<'a, Self::Receipt> {
        Box::pin(async move {
            let command = request.command;
            if request.outcome_id.prefix() != "cmd" || request.outcome_id == command.id {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let (_, installation, _, _) = ctx.financial.scope.parts();
            let scope = [installation, &ctx.namespace];
            let (cmd, key) = prepare(command.id, &scope, key, &command.input)?;
            let receipt = PgFinancialRunner::new(
                self.store.clone(),
                Start {
                    ctx,
                    driver: self.driver.as_ref(),
                    at: command.at,
                },
            )
            .dispatch(&ctx.financial, &key, cmd)
            .await?;
            let ReceiptResult::Accepted { body, .. } = &receipt.result else {
                return Ok(receipt);
            };
            let Claim {
                work: Some(record),
                egress: true,
            } = body.decode()?
            else {
                return Ok(receipt);
            };
            if receipt.replayed {
                let (_, outcome_key) = prepare(
                    request.outcome_id.clone(),
                    &scope,
                    receipt.id.as_str(),
                    &command.input,
                )?;
                let mut tx = self
                    .store
                    .begin_read(&ctx.financial.scope)
                    .await
                    .map_err(problem)?;
                let completed =
                    crate::adapters::receipt::completed_by_key(&mut tx, Finish::KIND, &outcome_key)
                        .await?;
                tx.commit().await.map_err(problem)?;
                if let Some(completed) = completed {
                    return Ok(completed);
                }
                if !matches!(command.input, FiscalWork::Callback { .. }) {
                    return Ok(receipt);
                }
            }
            let intent = record.intent;
            let (result, kind, archive_ref) = match command.input {
                FiscalWork::Register(_) => (
                    self.driver.register_receipt(&ctx.financial, &intent).await,
                    "register_response",
                    None,
                ),
                FiscalWork::LookupDue => (
                    self.driver.find_receipt(&ctx.financial, &intent).await,
                    "lookup_response",
                    None,
                ),
                FiscalWork::Callback { archive_ref, .. } => (
                    Ok(self
                        .driver
                        .verify_callback(&ctx.financial, &intent, &archive_ref)
                        .await?),
                    "callback",
                    Some(archive_ref),
                ),
            };
            let (outcome, kind) = match result {
                Ok(FiscalOutcome::Prepared) => (FiscalOutcome::Unknown, "transport_failure"),
                Ok(FiscalOutcome::Registered { receipt_ref }) if !valid_reference(&receipt_ref) => {
                    (FiscalOutcome::Unknown, "transport_failure")
                }
                Ok(outcome) => (outcome, kind),
                Err(_) => (FiscalOutcome::Unknown, "transport_failure"),
            };
            let report = Report {
                intent_ref: intent.id,
                claim_ref: receipt.id,
                kind,
                archive_ref,
                outcome,
            };
            let (cmd, key) = prepare(
                request.outcome_id,
                &scope,
                report.claim_ref.as_str(),
                &report,
            )?;
            PgFinancialRunner::new(
                self.store.clone(),
                Finish {
                    ctx,
                    report: &report,
                    at: command.at,
                },
            )
            .dispatch(&ctx.financial, &key, cmd)
            .await
        })
    }
}
