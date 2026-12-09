use super::support::TENANT;
use billium_store_pg::{PgStore, TenantScope};
use billium_testkit::TestPg19;
use sqlx::{Connection, PgConnection};
use std::error::Error;

pub(super) async fn install_active_session(
    pg: &TestPg19,
    store: &PgStore,
    scope: &TenantScope,
) -> Result<(), Box<dyn Error>> {
    // Pre-existing host control-plane state. The runtime can lock, but cannot activate a session.
    let mut seed = store.begin_write(scope).await?;
    let installation: String =
        sqlx::query_scalar("SELECT current_setting('billium.installation_ref')")
            .fetch_one(seed.conn())
            .await?;
    let mut owner = PgConnection::connect(&pg.admin_url()).await?;
    sqlx::query(
        "INSERT INTO billing_test.billium_financial_session
        (id, tenant_id, installation_ref, epoch, external_owner_session_ref, deployment_generation,
         external_attachment_generation, authority_epoch, state)
        VALUES ('ses_01J00000000000000000000000',$1,$2,1,'owner-1',1,1,1,'recovery')",
    )
    .bind(TENANT)
    .bind(&installation)
    .execute(&mut owner)
    .await?;
    sqlx::query("UPDATE billing_test.billium_financial_session SET state='active', activation_certificate_ref='certificate:1'")
        .execute(&mut owner).await?;

    sqlx::query("INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
        VALUES ('mod_01J00000000000000000000000',$1,$2,'platform','accepting',1,1,1),
               ('mod_01J00000000000000000000001',$1,$2,'ledger','accepting',1,1,1)")
        .bind(TENANT).bind(&installation).execute(seed.conn()).await?;
    seed.commit().await?;

    Ok(())
}
