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
while :; do
    docker-entrypoint.sh postgres "$@" </dev/null 3<&- &
    server=$!
    (
        IFS= read -r unused <&3 || :
        kill -INT "$server" 2>/dev/null || exit 0
        sleep 5
        kill -KILL "$server" 2>/dev/null || :
    ) &
    watcher=$!
    wait "$server"
    status=$?
    kill "$watcher" 2>/dev/null || :
    test -f /tmp/restart-postgres || exit "$status"
    rm /tmp/restart-postgres
done
"#;

/// Loopback-only PostgreSQL fixture. Share one instance per integration test binary.
///
/// ```no_run
/// use billium_testkit::TestPg19;
/// let pg = TestPg19::shared()?;
/// let bootstrap_url = pg.admin_url();
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct TestPostgres<const MAJOR: u32> {
    name: String,
    docker: Child,
    address: SocketAddr,
}

/// Production-major fixture used by integration tests.
pub type TestPg19 = TestPostgres<19>;

impl TestPg19 {
    /// Lazily start one server for this integration test binary, including parallel tests.
    pub fn shared() -> io::Result<&'static Self> {
        static PG: OnceLock<io::Result<TestPg19>> = OnceLock::new();
        PG.get_or_init(Self::start)
            .as_ref()
            .map_err(|error| io::Error::new(error.kind(), error.to_string()))
    }
}

impl<const MAJOR: u32> TestPostgres<MAJOR> {
    /// Launch the pinned image and wait for an authenticated query over TCP.
    pub fn start() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let name = format!(
            "billium-pg{MAJOR}-{}-{}-{}",
            std::process::id(),
            epoch.as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let image = match MAJOR {
            19 => "postgres:19.0-trixie",
            17 => "postgres:17",
            _ => return Err(io::Error::other("unsupported test fixture image")),
        };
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
                image,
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
            name: name.clone(),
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
                if version.trim().parse::<u32>().ok().map(|n| n / 10_000) != Some(MAJOR) {
                    return Err(io::Error::other(format!(
                        "expected PG{MAJOR}, got {version}"
                    )));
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

    /// Immediately stop and restart this fixture's postmaster on its original data directory.
    /// Call only from the binary that owns the database, between test operations.
    pub fn restart(&self) -> io::Result<()> {
        let output = Command::new("docker")
            .args(["exec", "-u", "postgres", &self.name, "sh", "-ec",
                r#"touch /tmp/restart-postgres
                   pg_ctl -D "$PGDATA" -m immediate -W stop
                   for attempt in $(seq 1 1800); do
                       if test ! -f /tmp/restart-postgres && pg_isready -qh 127.0.0.1; then exit 0; fi
                       sleep 0.1
                   done
                   echo "PostgreSQL did not finish crash recovery within three minutes" >&2
                   pg_ctl -D "$PGDATA" status >&2 || true
                   exit 1"#])
            .output()?;
        if output.status.success() {
            Ok(())
        } else {
            Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ))
        }
    }

    /// Administrative connection for migrations and creation of test roles.
    pub fn admin_url(&self) -> String {
        format!("postgres://postgres:fixture@{}/postgres", self.address)
    }
}

impl<const MAJOR: u32> Drop for TestPostgres<MAJOR> {
    fn drop(&mut self) {
        // wait() closes the attached stdin before waiting for docker run.
        let _ = self.docker.wait();
    }
}
