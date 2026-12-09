//! Reproducible, database-independent OpenAPI export through the server CLI.

use std::{
    error::Error,
    process::Command,
    time::{Duration, Instant},
};

#[test]
fn binary_exports_the_pinned_http_contract_without_a_database() -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    for (argument, expected) in [
        ("--openapi", billium_api::LEGACY_OPENAPI),
        ("--host-openapi", billium_api::HOST_OPERATIONS_OPENAPI),
    ] {
        let export = || {
            Command::new(env!("CARGO_BIN_EXE_billium-server"))
                .arg(argument)
                .output()
        };
        let first = export()?;
        let second = export()?;
        assert!(first.status.success() && second.status.success());
        assert_eq!(first.stdout, second.stdout);
        assert_eq!(first.stdout, expected.as_bytes());
        let artifact: serde_json::Value = serde_json::from_slice(&first.stdout)?;
        assert_eq!(artifact["openapi"], "3.1.0");
    }
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}
