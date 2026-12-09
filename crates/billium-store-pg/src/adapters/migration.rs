use super::{BillingSchema, StoreError};
use sqlx::{AssertSqlSafe, PgConnection, SqlSafeStr};
use sqlx_core::migrate::{Migration, MigrationType, Migrator};

const PLATFORM: &str = include_str!("../../../../migrations/platform/0001_installation_state.sql");

/// Applies checksummed platform DDL as the migration owner. Provision a separate
/// NOSUPERUSER NOBYPASSRLS billium_app role before installation. The dedicated
/// owner connection closes on return, releasing migration locks even on failure.
pub async fn migrate_platform(
    mut owner: PgConnection,
    schema: &BillingSchema,
) -> Result<(), StoreError> {
    let major: i32 = sqlx::query_scalar(
        "SELECT pg_catalog.current_setting('server_version_num')::integer / 10000",
    )
    .fetch_one(&mut owner)
    .await?;
    if major != 19 {
        return Err(StoreError::UnsupportedVersion);
    }
    let quoted = format!("\"{}\"", schema.0);
    // The only substitution in the static migration is a validated, quoted identifier.
    let sql = AssertSqlSafe(PLATFORM.replace("__SCHEMA__", &quoted)).into_sql_str();
    let mut migrator = Migrator::with_migrations(vec![Migration::new(
        1,
        "installation state".into(),
        MigrationType::Simple,
        sql,
        false,
    )]);
    migrator.dangerous_set_table_name(format!("{quoted}._billium_platform_migrations"));
    migrator.create_schema(quoted).run(&mut owner).await?;
    Ok(())
}
