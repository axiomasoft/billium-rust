use std::io;
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Ported from aifina-testkit. Static fixtures never run Drop. EOF on the
// attached stdin also stops postgres when its owning test process exits.
const WHILE_ATTACHED: &str = r#"
exec 3<&0
docker-entrypoint.sh postgres "$@" </dev/null 3<&- &
server=$!
(
    IFS= read -r unused <&3 || :
    kill -INT "$server" 2>/dev/null || exit 0
    sleep 5
    kill -KILL "$server" 2>/dev/null || :
) &
wait "$server"
"#;

/// Loopback-only PostgreSQL 19 fixture. Share one instance per integration test binary.
///
/// ```no_run
/// use billium_testkit::TestPg19;
/// let pg = TestPg19::shared()?;
/// let bootstrap_url = pg.admin_url();
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct TestPg19 {
    docker: Child,
    address: SocketAddr,
}

impl TestPg19 {
    /// Lazily start one server for this integration test binary, including parallel tests.
    pub fn shared() -> io::Result<&'static Self> {
        static PG: OnceLock<io::Result<TestPg19>> = OnceLock::new();
        PG.get_or_init(Self::start)
            .as_ref()
            .map_err(|error| io::Error::new(error.kind(), error.to_string()))
    }

    /// Launch the pinned image and wait for an authenticated query over TCP.
    pub fn start() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let name = format!(
            "billium-pg19-{}-{}-{}",
            std::process::id(),
            epoch.as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let docker = Command::new("docker")
            .args([
                "run",
                "--rm",
                "-i",
                "--attach",
                "stdin",
                "--attach",
                "stdout",
                "--name",
                &name,
                "-e",
                "POSTGRES_PASSWORD=fixture",
                "-p",
                "127.0.0.1::5432",
                "postgres:19.0-trixie",
                "sh",
                "-c",
                WHILE_ATTACHED,
                "billium-test",
                "-c",
                "timezone=UTC",
                "-c",
                "jit=off",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let mut pg = Self {
            docker,
            address: SocketAddr::from(([127, 0, 0, 1], 0)),
        };
        pg.address = pg.wait_ready(&name)?;
        Ok(pg)
    }

    fn wait_ready(&mut self, name: &str) -> io::Result<SocketAddr> {
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            if let Some(status) = self.docker.try_wait()? {
                return Err(io::Error::other(format!(
                    "docker run {name} exited with {status}"
                )));
            }
            let check = Command::new("docker")
                .args([
                    "exec",
                    "-e",
                    "PGPASSWORD=fixture",
                    name,
                    "psql",
                    "-XAt",
                    "-h",
                    "127.0.0.1",
                    "-U",
                    "postgres",
                    "-c",
                    "SHOW server_version_num",
                ])
                .output()?;
            if check.status.success() {
                let version = String::from_utf8_lossy(&check.stdout);
                if version.trim().parse::<u32>().ok().map(|n| n / 10_000) != Some(19) {
                    return Err(io::Error::other(format!("expected PG19, got {version}")));
                }
                let port = Command::new("docker")
                    .args(["port", name, "5432/tcp"])
                    .output()?;
                if !port.status.success() {
                    return Err(io::Error::other(
                        String::from_utf8_lossy(&port.stderr).into_owned(),
                    ));
                }
                return String::from_utf8_lossy(&port.stdout)
                    .trim()
                    .parse()
                    .map_err(io::Error::other);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "{name} readiness: {}",
                        String::from_utf8_lossy(&check.stderr)
                    ),
                ));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Administrative connection for migrations and creation of test roles.
    pub fn admin_url(&self) -> String {
        format!("postgres://postgres:fixture@{}/postgres", self.address)
    }
}

impl Drop for TestPg19 {
    fn drop(&mut self) {
        // wait() closes the attached stdin before waiting for docker run.
        let _ = self.docker.wait();
    }
}
