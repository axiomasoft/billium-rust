//! Reproducible, database-independent OpenAPI export through the server CLI.

use std::{
    error::Error,
    process::Command,
    time::{Duration, Instant},
};

#[test]
fn binary_exports_the_pinned_http_contract_without_a_database() -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    let export = || {
        Command::new(env!("CARGO_BIN_EXE_billium-server"))
            .arg("--openapi")
            .output()
    };
    let first = export()?;
    let second = export()?;
    assert!(first.status.success() && second.status.success());
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(first.stdout, billium_api::LEGACY_OPENAPI.as_bytes());
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}
