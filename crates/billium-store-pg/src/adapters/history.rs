use super::{
    control_receipt::{prepare, record},
    query::problem,
    receipt::{claim, unavailable},
};
use crate::{PgStore, TenantScope, TenantTx};
use billium_core::{PrefixedUlid, ProblemCode};
use billium_import::{
    ApplyHistory, ArchiveScope, ArchivedRow, HistoryKey, HistoryPreview, PreparedRow,
    PreviewHistory, SignedArchive, verify_archive,
};
use billium_platform::{CommandReceipt, JsonObject, valid_reference};
use billium_ports::{CommandBus, PortFuture, SemanticQuery, WireVerifier};

/// Recovery importer bound by the host to one import:apply grant and its source keys.
pub struct PgHistory {
    store: PgStore,
    target: TenantScope,
    grant: ArchiveScope,
    keys: Box<dyn WireVerifier>,
}

impl PgHistory {
    /// Bind the authenticated tenant/seller and authorized source lineage before accepting bytes.
    pub fn new(
        store: PgStore,
        target: TenantScope,
        source_installation: String,
        source_book: String,
        keys: Box<dyn WireVerifier>,
    ) -> Result<Self, ProblemCode> {
        if !valid_reference(&source_installation) || !valid_reference(&source_book) {
            return Err(ProblemCode::ValidationInvalid);
        }
        let grant = ArchiveScope {
            installation_ref: target.installation.clone(),
            seller_ref: target.seller.clone(),
            environment: target.environment.clone(),
            source_installation,
            source_book,
        };
        Ok(Self {
            store,
            target,
            grant,
            keys,
        })
    }

    fn source_key(&self) -> [&str; 3] {
        [
            &self.grant.installation_ref,
            &self.grant.source_installation,
            &self.grant.source_book,
        ]
    }

    fn preview(
        &self,
        scope: &TenantScope,
        archive: &SignedArchive,
    ) -> Result<HistoryPreview, ProblemCode> {
        if scope != &self.target {
            return Err(ProblemCode::AuthDenied);
        }
        verify_archive(self.keys.as_ref(), &self.grant, archive)
    }
}

impl SemanticQuery<PreviewHistory> for PgHistory {
    type Context = TenantScope;
    type Output = HistoryPreview;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        request: PreviewHistory,
    ) -> PortFuture<'a, HistoryPreview> {
        Box::pin(async move { Ok(self.preview(scope, &request.0)?) })
    }
}

impl CommandBus<ApplyHistory> for PgHistory {
    type Context = TenantScope;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        scope: &'a TenantScope,
        key: &'a str,
        request: ApplyHistory,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            let archive = self.preview(scope, &request.archive)?;
            if key != archive.batch_id || archive.digest != request.expected_digest {
                return Err(ProblemCode::IdempotencyConflict.into());
            }
            let source = &self.grant;
            let (command, key) = prepare(
                request.id,
                &self.source_key(),
                key,
                &serde_json::json!({"archiveDigest":archive.digest}),
            )?;
            let mut tx = self.store.begin_write(scope).await.map_err(problem)?;
            if let Some(previous) = claim(&mut tx, "platform.history.apply", &key, &command).await?
            {
                tx.commit().await.map_err(problem)?;
                return Ok(previous);
            }
            require_recovery(&mut tx).await?;
            sqlx::query("INSERT INTO billium_history_archive (receipt_id,archive_digest,archive_jcs,signature)
                VALUES ($1,$2,$3,$4)")
                .bind(command.id().as_str()).bind(&archive.digest).bind(archive.canonical).bind(request.archive.signature)
                .execute(tx.conn()).await.map_err(unavailable)?;
            let mut inserted = 0u32;
            let mut quarantined = 0u32;
            for row in &archive.rows {
                if save_row(&mut tx, source, row, command.id()).await? {
                    if row.quarantine_reason.is_some() {
                        quarantined += 1;
                    } else {
                        inserted += 1;
                    }
                }
            }
            let body = JsonObject::encode(
                &serde_json::json!({"batchId":archive.batch_id, "archiveDigest":archive.digest,
                "imported":inserted,"quarantined":quarantined}),
            )?;
            let receipt = record(
                &mut tx,
                &command,
                "history.snapshot_recorded",
                body,
                Some(("history.snapshot_recorded.v1", request.received_at)),
            )
            .await?;
            tx.commit().await.map_err(problem)?;
            Ok(receipt)
        })
    }
}

async fn save_row(
    tx: &mut TenantTx,
    source: &ArchiveScope,
    row: &PreparedRow,
    receipt: &PrefixedUlid,
) -> Result<bool, ProblemCode> {
    let columns = row.columns.canonical()?;
    let inserted = sqlx::query("INSERT INTO billium_history_row
        (source_installation,source_book,source_table,source_id,revision,alias,source_columns,quarantine_reason,receipt_id)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT DO NOTHING")
        .bind(&source.source_installation).bind(&source.source_book).bind(&row.key.table).bind(&row.key.source_id)
        .bind(row.key.revision).bind(row.alias.as_str()).bind(&columns).bind(row.quarantine_reason)
        .bind(receipt.as_str()).execute(tx.conn()).await.map_err(unavailable)?.rows_affected() == 1;
    if !inserted
        && !read_row(tx, source, &row.key)
            .await?
            .is_some_and(|old| old.columns == row.columns && old.alias == row.alias)
    {
        return Err(ProblemCode::IdempotencyConflict);
    }
    Ok(inserted)
}

async fn read_row(
    tx: &mut TenantTx,
    source: &ArchiveScope,
    key: &HistoryKey,
) -> Result<Option<ArchivedRow>, ProblemCode> {
    let row: Option<(String,String,Option<String>)> = sqlx::query_as("SELECT alias,source_columns,quarantine_reason FROM billium_history_row
        WHERE source_installation=$1 AND source_book=$2 AND source_table=$3 AND source_id=$4 AND revision=$5")
        .bind(&source.source_installation).bind(&source.source_book).bind(&key.table).bind(&key.source_id)
        .bind(key.revision).fetch_optional(tx.conn()).await.map_err(unavailable)?;
    row.map(|(alias, columns, quarantine_reason)| {
        Ok(ArchivedRow {
            alias: PrefixedUlid::parse(&alias).map_err(|_| ProblemCode::LookupUnavailable)?,
            columns: JsonObject::parse(columns.as_bytes())?,
            quarantine_reason,
            key: key.clone(),
        })
    })
    .transpose()
}

impl SemanticQuery<HistoryKey> for PgHistory {
    type Context = TenantScope;
    type Output = Option<ArchivedRow>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        key: HistoryKey,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            if scope != &self.target {
                return Err(ProblemCode::AuthDenied.into());
            }
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let row = read_row(&mut tx, &self.grant, &key).await?;
            tx.commit().await.map_err(problem)?;
            Ok(row)
        })
    }
}

pub(super) async fn require_recovery(tx: &mut TenantTx) -> Result<(), ProblemCode> {
    // Hold the recovery session against activation until the archive and receipt commit.
    let state: Option<String> = sqlx::query_scalar(
        "SELECT state FROM billium_financial_session ORDER BY epoch DESC LIMIT 1 FOR SHARE",
    )
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM billium_financial_session WHERE state IN ('active','sealing'))",
    )
    .fetch_one(tx.conn())
    .await
    .map_err(unavailable)?;
    if state.as_deref() != Some("recovery") || active {
        return Err(ProblemCode::RecoveryRequired);
    }
    Ok(())
}

mod replay;
