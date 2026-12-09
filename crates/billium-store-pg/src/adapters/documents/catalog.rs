use billium_core::{DecimalId, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_documents::{DocumentFinalization, DocumentProfile, DocumentSeries};
use billium_platform::{AppliedCommand, FinancialCommand};
use serde_json::json;

use super::{DocumentMutation, accepted, decode};
use crate::{
    TenantTx,
    adapters::{control_receipt::with_prefix, receipt::unavailable},
};

impl DocumentMutation for DocumentProfile {
    const KIND: &'static str = "documents.profile.register.v1";

    async fn apply(
        self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        _: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        if self.profile_ref.prefix() != "dpr"
            || self.supported_types.is_empty()
            || self.supported_types.len() > 2
            || matches!(self.supported_types.as_slice(), [left, right] if left == right)
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        let body = command.input().canonical()?;
        sqlx::query(
            "INSERT INTO billium_document_profile (id,profile_ref,version,body)
             VALUES ($1,$2,$3,$4)
             ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,profile_ref,version) DO NOTHING",
        )
        .bind(with_prefix(command.id(), "dpr")?.as_str())
        .bind(self.profile_ref.as_str()).bind(self.version.get()).bind(body)
        .execute(tx.conn()).await.map_err(unavailable)?;
        if load_profile(tx, &self.profile_ref, self.version).await? != self {
            return Err(ProblemCode::IdempotencyConflict);
        }
        accepted(
            "documents.profile.registered",
            &json!({
                "profileRef": self.profile_ref, "version": self.version,
            }),
        )
    }
}

impl DocumentMutation for DocumentSeries {
    const KIND: &'static str = "documents.series.create.v1";

    async fn apply(
        self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        _: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        self.validate()?;
        let body = command.input().canonical()?;
        sqlx::query(
            "INSERT INTO billium_document_series (id,series_ref,period_key,body)
             VALUES ($1,$2,$3,$4)
             ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,series_ref,period_key) DO NOTHING",
        )
        .bind(with_prefix(command.id(), "ser")?.as_str())
        .bind(self.series_ref.as_str()).bind(&self.period_key).bind(&body)
        .execute(tx.conn()).await.map_err(unavailable)?;
        let stored: String = sqlx::query_scalar(
            "SELECT body FROM billium_document_series WHERE series_ref=$1 AND period_key=$2",
        )
        .bind(self.series_ref.as_str())
        .bind(&self.period_key)
        .fetch_one(tx.conn())
        .await
        .map_err(unavailable)?;
        if body != stored {
            return Err(ProblemCode::IdempotencyConflict);
        }
        accepted(
            "documents.series.created",
            &json!({
                "seriesRef": self.series_ref, "periodKey": self.period_key,
            }),
        )
    }
}

impl DocumentMutation for DocumentFinalization {
    const KIND: &'static str = "documents.finalization.attach_snapshot.v1";

    async fn apply(
        self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        _: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let profile = load_profile(tx, &self.profile_ref, self.profile_version).await?;
        if !profile.supported_types.contains(&self.document_type) {
            return Err(ProblemCode::ValidationInvalid);
        }
        let totals = self.totals()?;
        let body = command.input().canonical()?;
        sqlx::query(
            "INSERT INTO billium_document_finalization
             (id,profile_ref,profile_version,approved_snapshot_digest,body) VALUES ($1,$2,$3,$4,$5)
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(self.finalization_ref.as_str())
        .bind(self.profile_ref.as_str())
        .bind(self.profile_version.get())
        .bind(command.digest())
        .bind(body)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
        let digest: Option<String> = sqlx::query_scalar(
            "SELECT approved_snapshot_digest FROM billium_document_finalization WHERE id=$1",
        )
        .bind(self.finalization_ref.as_str())
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?;
        if digest.as_deref() != Some(command.digest()) {
            return Err(ProblemCode::IdempotencyConflict);
        }
        accepted(
            "documents.finalization.snapshot_attached",
            &json!({
                "finalizationRef": self.finalization_ref,
                "approvedSnapshotDigest": command.digest(),
                "subtotal": totals.subtotal(), "tax": totals.tax(), "total": totals.total(),
            }),
        )
    }
}

pub(super) async fn load_profile(
    tx: &mut TenantTx,
    profile_ref: &PrefixedUlid,
    version: DecimalId,
) -> Result<DocumentProfile, ProblemCode> {
    let body: String = sqlx::query_scalar(
        "SELECT body FROM billium_document_profile WHERE profile_ref=$1 AND version=$2",
    )
    .bind(profile_ref.as_str())
    .bind(version.get())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::ReferenceUnknown)?;
    decode(&body)
}
