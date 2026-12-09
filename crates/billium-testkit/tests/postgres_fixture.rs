//! Check the bootstrap URL from the host against the shared test server.
use billium_testkit::TestPg19;
use std::process::Command;

#[test]
#[ignore = "requires Docker with postgres:19.0-trixie and a host psql client"]
fn shared_postgres_accepts_host_connections() -> std::io::Result<()> {
    let barrier = std::sync::Barrier::new(4);
    let first = std::thread::scope(|scope| -> std::io::Result<_> {
        let callers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    TestPg19::shared()
                })
            })
            .collect();
        let mut instances = callers.into_iter().map(|t| t.join().unwrap());
        let first = instances.next().unwrap()?;
        for other in instances {
            assert!(std::ptr::eq(first, other?));
        }
        Ok(first)
    })?;
    let query = Command::new("psql")
        .args([
            "-XAt",
            "--dbname",
            &first.admin_url(),
            "-c",
            "SELECT current_setting('server_version_num')::integer / 10000",
        ])
        .output()?;
    assert!(
        query.status.success(),
        "{}",
        String::from_utf8_lossy(&query.stderr)
    );
    assert_eq!(query.stdout, b"19\n");
    Ok(())
}
