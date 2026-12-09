use sqlx::PgConnection;
use std::{error::Error, time::Duration};

/// The only competing sessions are the two operations in this binary's fixture.
pub(super) async fn blocked_writer(admin: &mut PgConnection) -> Result<(), Box<dyn Error>> {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM pg_stat_activity WHERE usename='billium_app'
                 AND cardinality(pg_blocking_pids(pid))>0)",
            )
            .fetch_one(&mut *admin)
            .await?;
            if blocked {
                return Ok::<_, sqlx::Error>(());
            }
            tokio::task::yield_now().await;
        }
    })
    .await??;
    Ok(())
}
