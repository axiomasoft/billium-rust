//! Drive `billium-ci zero-skip` the way the CI zero-skip job does.

use std::io;
use std::process::{Command, Output};

fn run(name: &str, log: &str) -> io::Result<Output> {
    let path = std::env::temp_dir().join(format!("billium-ci-{}-{name}.log", std::process::id()));
    std::fs::write(&path, log)?;
    let output = Command::new(env!("CARGO_BIN_EXE_billium-ci"))
        .args(["zero-skip", "--cargo-report"])
        .arg(&path)
        .output();
    std::fs::remove_file(&path)?;
    output
}

#[test]
fn a_shard_without_ignored_tests_passes() -> io::Result<()> {
    let output = run(
        "green",
        "     Running tests/a.rs (deps/a-1)\n\
         test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
    )?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.stdout,
        b"billium-ci zero-skip: 2 passed in 1 suites, 0 ignored\n"
    );
    Ok(())
}

#[test]
fn an_ignored_test_fails_the_check() -> io::Result<()> {
    let output = run(
        "ignored",
        "     Running tests/b.rs (deps/b-1)\n\
         test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
    )?;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("1 test(s) were ignored"), "{stderr}");
    Ok(())
}
