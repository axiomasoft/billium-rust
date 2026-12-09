use super::{BillingSchema, StoreError};
use crate::TenantScope;
use sqlx::{PgConnection, PgPool, Postgres, Row, Transaction};

/// Runtime entry point, configured with the billium_app pool and its installation schema.
#[derive(Clone)]
pub struct PgStore {
    pool: PgPool,
    pub(super) schema: BillingSchema,
}

impl PgStore {
    /// Uses an application pool separate from the migration owner.
    pub fn new(pool: PgPool, schema: BillingSchema) -> Self {
        Self { pool, schema }
    }

    /// Starts a read-only repeatable snapshot under the caller's RLS scope.
    pub async fn begin_read(&self, scope: &TenantScope) -> Result<TenantTx, StoreError> {
        let tx = self
            .pool
            .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await?;
        self.bind_scope(tx, scope).await
    }

    /// Starts the transaction shared by all participants of a root command.
    pub async fn begin_write(&self, scope: &TenantScope) -> Result<TenantTx, StoreError> {
        let tx = self
            .pool
            .begin_with("BEGIN ISOLATION LEVEL READ COMMITTED")
            .await?;
        self.bind_scope(tx, scope).await
    }

    async fn bind_scope(
        &self,
        mut tx: Transaction<'static, Postgres>,
        scope: &TenantScope,
    ) -> Result<TenantTx, StoreError> {
        // First statement after BEGIN. Every setting is transaction-local, including
        // the search path. Put pg_temp last so temp relations cannot shadow our schema.
        let settings = sqlx::query(
            "SELECT pg_catalog.current_setting('server_version_num')::integer / 10000,
                    rolname = 'billium_app' AND NOT rolsuper AND NOT rolbypassrls,
                    EXISTS (SELECT FROM pg_catalog.pg_namespace
                             WHERE nspname::text = $5 AND pg_catalog.has_schema_privilege(oid, 'USAGE')
                               AND NOT pg_catalog.has_schema_privilege(oid, 'CREATE')),
                    pg_catalog.set_config('billium.tenant_id', $1, true),
                    pg_catalog.set_config('billium.installation_ref', $2, true),
                    pg_catalog.set_config('billium.seller_ref', $3, true),
                    pg_catalog.set_config('billium.environment', $4, true),
                    pg_catalog.set_config('search_path', 'pg_catalog,' || pg_catalog.quote_ident($5) || ',pg_temp', true)
               FROM pg_catalog.pg_roles WHERE rolname = current_user",
        )
        .bind(scope.tenant.as_str())
        .bind(&scope.installation)
        .bind(&scope.seller)
        .bind(&scope.environment)
        .bind(&self.schema.0)
        .fetch_one(&mut *tx)
        .await?;
        if settings.try_get::<i32, _>(0)? != 19 {
            return Err(StoreError::UnsupportedVersion);
        }
        if !settings.try_get::<bool, _>(1)? {
            return Err(StoreError::RuntimeRole);
        }
        if !settings.try_get::<bool, _>(2)? {
            return Err(StoreError::SchemaPrivileges);
        }
        Ok(TenantTx(tx))
    }
}

/// Active, scoped transaction. Dropping it without committing rolls it back.
pub struct TenantTx(Transaction<'static, Postgres>);

impl TenantTx {
    /// Borrows the connection for repository operations inside the root transaction.
    pub fn conn(&mut self) -> &mut PgConnection {
        &mut self.0
    }

    /// Commits every participant's writes together.
    pub async fn commit(self) -> Result<(), StoreError> {
        Ok(self.0.commit().await?)
    }

    /// Explicitly discards every participant's writes.
    pub async fn rollback(self) -> Result<(), StoreError> {
        Ok(self.0.rollback().await?)
    }
}
