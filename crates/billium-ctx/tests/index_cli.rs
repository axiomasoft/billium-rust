//! Exercise the published CLI with real workspace facts and an initially absent index.
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

fn cli(dir: &Path, args: &[&str]) -> std::io::Result<Vec<u8>> {
    let output = Command::new(env!("CARGO_BIN_EXE_billium-ctx"))
        .current_dir(dir)
        .args(args)
        .output()?;
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

#[test]
fn locate_and_slice_resolve_the_billing_money_declaration() -> std::io::Result<()> {
    let start = Instant::now();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let file = "crates/billium-core/src/domain/money.rs";
    let source = include_str!("../../billium-core/src/domain/money.rs");
    let line = source
        .lines()
        .position(|s| s.starts_with("pub struct Money {"))
        .expect("Money declaration")
        + 1;
    for (command, term, field, limit) in [
        ("locate", "Money", "matches", 2560),
        ("slice", "billium-core", "symbols", 12288),
        ("slice", "Money", "symbols", 12288),
    ] {
        let bytes = cli(dir, &[command, term])?;
        assert!(bytes.len() <= limit);
        let result: Value = serde_json::from_slice(&bytes).expect("JSON response");
        let money = result[field]
            .as_array()
            .expect("symbol list")
            .iter()
            .find(|s| s["name"] == "Money")
            .expect("Money in the published index");
        assert_eq!(money["kind"], "struct");
        assert_eq!(money["file"], file);
        assert_eq!(money["line"], line);
        if command == "slice" {
            assert_eq!(money["signature"], "pub struct Money");
            assert_eq!(result["crate"], "billium-core");
        } else {
            assert_eq!(money["crate"], "billium-core");
        }
    }
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}

#[test]
fn build_publishes_a_reproducible_workspace_index() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let src = dir.join("member/src");
    fs::create_dir_all(&src)?;
    fs::write(
        dir.join("Cargo.toml"),
        "[workspace]\nmembers = ['member']\nresolver = '3'\n",
    )?;
    fs::write(
        dir.join("member/Cargo.toml"),
        "[package]\nname = 'sample'\nversion = '0.1.0'\nedition = '2024'\n",
    )?;
    fs::write(
        src.join("lib.rs"),
        "// pub struct Comment;\nstruct Hidden;\npub struct Visible;\n",
    )?;

    let start = Instant::now();
    let artifact = dir.join("architecture/generated/ast-facts.json");
    cli(&src, &["build"])?;
    let first = fs::read(&artifact)?;
    let index: Value = serde_json::from_slice(&first)?;
    assert_eq!(index["schemaVersion"], 1);
    assert_eq!(
        index["sourceTreeSha256"].as_str().expect("revision").len(),
        64
    );
    assert_eq!(
        index["crates"][0]["publicSymbols"],
        serde_json::json!([{
            "name":"Visible","kind":"struct","signature":"pub struct Visible","file":"member/src/lib.rs","line":3
        }])
    );
    cli(dir, &["build"])?;
    assert_eq!(fs::read(&artifact)?, first);
    cli(dir, &["verify-freshness"])?;
    let assert_stale = || -> std::io::Result<()> {
        let output = Command::new(env!("CARGO_BIN_EXE_billium-ctx"))
            .current_dir(dir)
            .arg("verify-freshness")
            .output()?;
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("stale ast-facts.json"));
        Ok(())
    };
    let mut incomplete = index;
    incomplete["crates"][0]["publicSymbols"] = serde_json::json!([]);
    fs::write(&artifact, serde_json_canonicalizer::to_vec(&incomplete)?)?;
    assert_stale()?;
    fs::write(&artifact, &first)?;
    fs::write(src.join("lib.rs"), "pub struct Renamed;")?;
    assert_stale()?;
    cli(dir, &["build"])?;
    cli(dir, &["verify-freshness"])?;
    assert_ne!(fs::read(&artifact)?, first);
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}
