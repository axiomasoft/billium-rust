use billium_store_pg::{PgStore, TenantScope};
use std::error::Error;

macro_rules! tables {
    ($($name:literal),+ $(,)?) => {
        &[$(($name,concat!("SELECT EXISTS (SELECT FROM ",$name,")"))),+]
    };
}
pub(super) use tables;

/// The caller supplies populated, seller-scoped relations from the test fixture.
pub(super) async fn assert_isolated(
    store: &PgStore,
    scope: &TenantScope,
    tables: &[(&str, &'static str)],
) -> Result<(), Box<dyn Error>> {
    let (tenant, installation, seller, environment) = scope.parts();
    let mut own = store.begin_read(scope).await?;
    let role: String = sqlx::query_scalar("SELECT current_user::text")
        .fetch_one(own.conn())
        .await?;
    assert_eq!(role, "billium_app");
    let other_tenant = TenantScope::new(
        "ten_01J00000000000000000000001",
        installation,
        seller,
        environment,
    )?;
    let other_seller = TenantScope::new(tenant, installation, "isolated-seller", environment)?;
    for &(table, sql) in tables {
        let protected:bool=sqlx::query_scalar("SELECT c.relrowsecurity AND c.relforcerowsecurity AND EXISTS (
            SELECT FROM pg_policy p WHERE p.polrelid=c.oid AND p.polname='axg_tenant' AND NOT p.polpermissive
            AND current_user::regrole=ANY(p.polroles)) AND EXISTS (
            SELECT FROM pg_policy p WHERE p.polrelid=c.oid AND p.polname='axg_scope_seller' AND p.polpermissive
            AND current_user::regrole=ANY(p.polroles)) FROM pg_class c WHERE c.oid=to_regclass($1)")
            .bind(table).fetch_one(own.conn()).await?;
        assert!(protected, "{table} lacks a paired FORCE RLS policy");
        assert!(
            sqlx::query_scalar::<_, bool>(sql)
                .fetch_one(own.conn())
                .await?,
            "empty fixture for {table}"
        );
    }
    own.commit().await?;
    for hidden in [other_tenant, other_seller] {
        let mut tx = store.begin_read(&hidden).await?;
        for &(table, sql) in tables {
            assert!(
                !sqlx::query_scalar::<_, bool>(sql)
                    .fetch_one(tx.conn())
                    .await?,
                "visible foreign row in {table}"
            );
        }
        tx.commit().await?;
    }
    Ok(())
}
