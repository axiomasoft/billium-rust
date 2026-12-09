use billium_testkit::TestPg19;
use sqlx::{Connection, PgConnection};
use std::error::Error;

pub(super) async fn recover(
    pg: &TestPg19,
    victim: &mut PgConnection,
) -> Result<(), Box<dyn Error>> {
    let boot = || sqlx::query_scalar::<_, String>("SELECT pg_postmaster_start_time()::text");
    let previous = boot().fetch_one(&mut *victim).await?;
    pg.restart()?;
    let mut fresh = PgConnection::connect(&pg.admin_url()).await?;
    assert_ne!(previous, boot().fetch_one(&mut fresh).await?);
    assert!(sqlx::query("SELECT 1").execute(victim).await.is_err());
    Ok(())
}
