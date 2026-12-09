use billium_testkit::TestPg19;
use ed25519_dalek::SigningKey;
use serde_json::Value;
use std::{
    error::Error,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};

pub(super) struct Server(pub(super) Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(super) fn start(
    pg: &TestPg19,
    config: &Value,
    server_key: &SigningKey,
) -> Result<(Server, String), Box<dyn Error>> {
    start_at(&pg.admin_url(), config, server_key)
}

pub(super) fn start_at(
    database: &str,
    config: &Value,
    server_key: &SigningKey,
) -> Result<(Server, String), Box<dyn Error>> {
    let file = tempfile::NamedTempFile::new()?;
    std::fs::write(file.path(), config.to_string())?;
    let mut url = reqwest::Url::parse(database)?;
    url.set_username("billium_app")
        .map_err(|_| "invalid PG URL")?;
    url.set_password(Some("fixture"))
        .map_err(|_| "invalid PG URL")?;
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_billium-server"))
            .env("DATABASE_URL", url.as_str())
            .env("BILLIUM_HOST_CONFIG", file.path())
            .env("BILLIUM_SIGNING_SEED", hex::encode(server_key.to_bytes()))
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let mut addr = String::new();
    BufReader::new(server.0.stdout.take().ok_or("missing listener address")?)
        .read_line(&mut addr)?;
    let origin = format!("http://{}", addr.trim());
    Ok((server, origin))
}
