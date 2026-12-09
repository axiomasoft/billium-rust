use super::{PgHistory, read_row, require_recovery, save_row};
use crate::adapters::{
    control_receipt::{prepare, record, scoped_key},
    query::problem,
    receipt::{claim, completed_by_key, unavailable},
};
use crate::{TenantScope, TenantTx};
use billium_core::ProblemCode;
use billium_import::{
    HistoryPreview, ReconcileHistory, ResumeHistory, SignedArchive, barrier_report,
};
use billium_platform::{CommandReceipt, JsonObject, ReceiptResult};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};

const RESUME: &str = "platform.history.resume";

impl PgHistory {
    async fn stored_preview(
        &self,
        tx: &mut TenantTx,
        scope: &TenantScope,
        batch: &ReconcileHistory,
        key: &str,
    ) -> Result<(HistoryPreview, String), ProblemCode> {
        let (id, digest, text, signature): (String,String,String,String) = sqlx::query_as(
            "SELECT a.receipt_id,a.archive_digest,a.archive_jcs,a.signature
             FROM billium_history_archive a JOIN billium_idempotency_receipt r ON r.id=a.receipt_id
             WHERE r.command_kind='platform.history.apply' AND r.command_key=$1 AND r.outcome='accepted'")
            .bind(key).fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
        if digest != batch.archive_digest {
            return Err(ProblemCode::IdempotencyConflict);
        }
        let preview = self.preview(
            scope,
            &SignedArchive {
                bytes: text.into_bytes(),
                signature,
            },
        )?;
        if preview.digest != digest || preview.batch_id != batch.batch_id {
            return Err(ProblemCode::IdempotencyConflict);
        }
        Ok((preview, id))
    }
}

impl CommandBus<ResumeHistory> for PgHistory {
    type Context = TenantScope;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        scope: &'a TenantScope,
        key: &'a str,
        request: ResumeHistory,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            if scope != &self.target {
                return Err(ProblemCode::AuthDenied.into());
            }
            let batch = request.batch;
            if key != batch.batch_id {
                return Err(ProblemCode::IdempotencyConflict.into());
            }
            let (command, key) = prepare(
                request.id,
                &self.source_key(),
                key,
                &serde_json::json!({"archiveDigest": batch.archive_digest}),
            )?;
            let mut tx = self.store.begin_write(scope).await.map_err(problem)?;
            if let Some(previous) = claim(&mut tx, RESUME, &key, &command).await? {
                tx.commit().await.map_err(problem)?;
                return Ok(previous);
            }
            require_recovery(&mut tx).await?;
            let (archive, snapshot_id) = self.stored_preview(&mut tx, scope, &batch, &key).await?;
            let snapshot_id = billium_core::PrefixedUlid::parse_with_prefix("cmd", &snapshot_id)
                .map_err(|_| ProblemCode::LookupUnavailable)?;
            for row in &archive.tail {
                save_row(&mut tx, &self.grant, row, &snapshot_id).await?;
            }
            let rows = archive.rows.iter().chain(&archive.tail);
            let mut persisted = Vec::new();
            for row in rows.clone() {
                let found = read_row(&mut tx, &self.grant, &row.key)
                    .await?
                    .ok_or(ProblemCode::RecoveryRequired)?;
                if found.quarantine_reason.is_some()
                    || found.columns != row.columns
                    || found.alias != row.alias
                {
                    return Err(ProblemCode::RecoveryRequired.into());
                }
                persisted.push(found);
            }
            let expected = barrier_report(
                &scope.seller,
                &archive.through_cursor,
                rows.map(|r| (&r.key, &r.columns)),
            )?;
            let actual = barrier_report(
                &scope.seller,
                &archive.through_cursor,
                persisted.iter().map(|r| (&r.key, &r.columns)),
            )?;
            if actual != expected {
                return Err(ProblemCode::RecoveryRequired.into());
            }
            let body = JsonObject::encode(
                &serde_json::json!({"batchId":batch.batch_id,"archiveDigest":archive.digest,"snapshotReceipt":snapshot_id.as_str(),"report":actual}),
            )?;
            let receipt = record(
                &mut tx,
                &command,
                "history.tail_reconciled",
                body,
                Some(("history.tail_reconciled.v1", request.received_at)),
            )
            .await?;
            tx.commit().await.map_err(problem)?;
            Ok(receipt)
        })
    }
}

impl SemanticQuery<ReconcileHistory> for PgHistory {
    type Context = TenantScope;
    type Output = JsonObject;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        batch: ReconcileHistory,
    ) -> PortFuture<'a, JsonObject> {
        Box::pin(async move {
            if scope != &self.target {
                return Err(ProblemCode::AuthDenied.into());
            }
            let key = scoped_key(&self.source_key(), &batch.batch_id)?;
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let receipt = completed_by_key(&mut tx, RESUME, &key)
                .await?
                .ok_or(ProblemCode::ReferenceUnknown)?;
            let ReceiptResult::Accepted { body, .. } = receipt.result else {
                return Err(ProblemCode::RecoveryRequired.into());
            };
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Completed {
                archive_digest: String,
                report: JsonObject,
            }
            let completed: Completed = body.decode()?;
            if completed.archive_digest != batch.archive_digest {
                return Err(ProblemCode::IdempotencyConflict.into());
            }
            tx.commit().await.map_err(problem)?;
            Ok(completed.report)
        })
    }
}
