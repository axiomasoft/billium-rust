use billium_collection::{ConsentBinding, ConsentFence, ConsentKey, RevokeConsent};
use billium_core::{DecimalId, ProblemCode};
use billium_execution::MerchantRevision;
use billium_platform::{AppliedCommand, FinancialCommand, JsonObject, OperationClass};
use serde_json::json;

use super::{
    super::control_receipt::{applied, with_prefix},
    Mutation, Operation, TenantTx, unavailable,
};

pub(super) struct Guard {
    pub revision: i64,
    pub active_version: i64,
    pub source_revision: i64,
    pub cancellation_generation: i64,
    pub tombstoned: bool,
}

impl Guard {
    pub(super) fn fence(&self) -> ConsentFence {
        ConsentFence {
            source_revision: self.source_revision,
            cancellation_generation: self.cancellation_generation,
        }
    }

    pub(super) fn check(&self, key: &ConsentKey) -> Result<(), ProblemCode> {
        if self.tombstoned || self.active_version != key.consent_version.get() {
            return Err(ProblemCode::OperationFinancialHold);
        }
        Ok(())
    }
}

pub(super) async fn lock_guard(
    tx: &mut TenantTx,
    consent_ref: &str,
) -> Result<Option<Guard>, ProblemCode> {
    let row: Option<(i64, i64, i64, i64, bool)> = sqlx::query_as(
        "SELECT revision,active_version,source_revision,cancellation_generation,tombstoned
         FROM billium_collection_consent_guard WHERE consent_ref=$1 FOR UPDATE",
    )
    .bind(consent_ref)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    Ok(row.map(
        |(revision, active_version, source_revision, cancellation_generation, tombstoned)| Guard {
            revision,
            active_version,
            source_revision,
            cancellation_generation,
            tombstoned,
        },
    ))
}

pub(super) async fn read_binding(
    tx: &mut TenantTx,
    namespace: &str,
    consent_ref: &str,
    version: i64,
) -> Result<ConsentBinding, ProblemCode> {
    let body: String = sqlx::query_scalar(
        "SELECT body FROM billium_collection_consent_binding
         WHERE namespace=$1 AND consent_ref=$2 AND consent_version=$3",
    )
    .bind(namespace)
    .bind(consent_ref)
    .bind(version)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::ReferenceUnknown)?;
    JsonObject::parse(body.as_bytes())?.decode()
}

impl Mutation for ConsentBinding {
    const KIND: &'static str = "collection.consent.bind.v1";

    async fn apply(
        self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        op: &Operation<'_, Self>,
    ) -> Result<AppliedCommand, ProblemCode> {
        let namespace = &op.ctx.namespace;
        let key = &self.key;
        let merchant: String = sqlx::query_scalar(
            "SELECT body FROM billium_execution_merchant_revision WHERE namespace=$1 AND revision_ref=$2",
        ).bind(namespace).bind(&self.merchant_revision_ref)
            .fetch_optional(tx.conn()).await.map_err(unavailable)?.ok_or(ProblemCode::ReferenceUnknown)?;
        self.validate(&JsonObject::parse(merchant.as_bytes())?.decode::<MerchantRevision>()?)?;

        let previous = lock_guard(tx, &key.consent_ref).await?;
        if let Some(guard) = &previous {
            if guard.tombstoned {
                return Err(ProblemCode::OperationFinancialHold);
            }
            self.supersede(
                &read_binding(tx, namespace, &key.consent_ref, guard.active_version).await?,
            )?;
        } else if self.supersedes_consent_version.is_some() {
            return Err(ProblemCode::ReferenceUnknown);
        }
        let id = with_prefix(cmd.id(), "cns")?;
        let n = sqlx::query(
            "INSERT INTO billium_collection_consent_binding (id,namespace,consent_ref,consent_version,body)
             VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
        ).bind(id.as_str()).bind(namespace).bind(&key.consent_ref).bind(key.consent_version.get())
            .bind(JsonObject::encode(&self)?.canonical()?).execute(tx.conn()).await.map_err(unavailable)?;
        if n.rows_affected() != 1 {
            return Err(ProblemCode::IdempotencyConflict);
        }

        let revision: Option<i64> = sqlx::query_scalar(
            "INSERT INTO billium_collection_consent_guard
             (id,consent_ref,active_version,source_revision,cancellation_generation)
             VALUES ($1,$2,$3,$4,$5)
             ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,consent_ref) DO UPDATE
             SET active_version=excluded.active_version, revision=billium_collection_consent_guard.revision+1,
                 source_revision=excluded.source_revision, cancellation_generation=excluded.cancellation_generation
             WHERE billium_collection_consent_guard.revision=$6
             RETURNING revision",
        ).bind(with_prefix(cmd.id(), "cgd")?.as_str()).bind(&key.consent_ref).bind(key.consent_version.get())
            .bind(self.fence.source_revision).bind(self.fence.cancellation_generation)
            .bind(previous.map(|guard| guard.revision)).fetch_optional(tx.conn()).await.map_err(unavailable)?;
        let revision = DecimalId::new(revision.ok_or(ProblemCode::IdempotencyConflict)?)
            .map_err(|_| ProblemCode::LookupUnavailable)?;
        let body =
            JsonObject::encode(&json!({"bindingRef":id,"consent":key,"guardRevision":revision}))?;
        applied(cmd, "collection.consent.bound.v1", body, op.at, true)
    }
}

impl Mutation for RevokeConsent {
    const KIND: &'static str = "collection.consent.revoke.v1";
    const CLASS: OperationClass = OperationClass::FrozenIntentCompletion;

    async fn apply(
        self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        op: &Operation<'_, Self>,
    ) -> Result<AppliedCommand, ProblemCode> {
        let key = &self.key;
        let guard = lock_guard(tx, &key.consent_ref)
            .await?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        let binding = read_binding(
            tx,
            &op.ctx.namespace,
            &key.consent_ref,
            guard.active_version,
        )
        .await?;
        if &binding.key != key {
            return Err(ProblemCode::AuthDenied);
        }
        self.validate(guard.revision, guard.fence())?;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE billium_collection_consent_guard
             SET tombstoned=true,revision=revision+1,source_revision=$2,cancellation_generation=$3
             WHERE consent_ref=$1 RETURNING revision",
        )
        .bind(&key.consent_ref)
        .bind(self.fence.source_revision)
        .bind(self.fence.cancellation_generation)
        .fetch_one(tx.conn())
        .await
        .map_err(unavailable)?;
        let id = with_prefix(cmd.id(), "tmb")?;
        sqlx::query(
            "INSERT INTO billium_collection_guard_tombstone (id,consent_ref,guard_revision,body) VALUES ($1,$2,$3,$4)",
        ).bind(id.as_str()).bind(&key.consent_ref).bind(revision)
            .bind(cmd.input().canonical()?).execute(tx.conn()).await.map_err(unavailable)?;
        let revision = DecimalId::new(revision).map_err(|_| ProblemCode::LookupUnavailable)?;
        let body = JsonObject::encode(
            &json!({"tombstoneRef":id,"consent":key,"guardRevision":revision,"kind":self.kind}),
        )?;
        applied(cmd, "collection.consent.revoked.v1", body, op.at, true)
    }
}
