use billium_testkit::TestPg19;
use std::{
    error::Error,
    future::Future,
    time::{Duration, Instant},
};

/// Crash this private server while the command is waiting to publish its outbox row.
pub(super) async fn interrupt<R, E>(
    pg: &TestPg19,
    interrupted: impl Future<Output = Result<R, E>>,
) -> Result<Duration, Box<dyn Error>> {
    let start = Instant::now();
    use sqlx::{Connection, PgConnection};
    let mut admin = PgConnection::connect(&pg.admin_url()).await?;
    let mut barrier = admin.begin().await?;
    sqlx::query("LOCK TABLE billing_test.billium_outbox_event IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *barrier)
        .await?;
    let crash = async move {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        tokio::time::timeout_at(deadline, async {
            loop {
                let waiting: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT FROM pg_locks WHERE NOT granted
                    AND relation='billing_test.billium_outbox_event'::regclass)",
                )
                .fetch_one(&mut *barrier)
                .await?;
                if waiting {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok::<_, sqlx::Error>(())
        })
        .await??;
        pg.restart()?;
        Ok::<_, Box<dyn Error>>(())
    };
    let (failed, restarted) = tokio::join!(interrupted, crash);
    restarted?;
    assert!(failed.is_err());
    Ok(start.elapsed())
}
