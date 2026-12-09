//! Exercise the same lint command that the scoped gate builds and invokes.

use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn clean_donor_sample_passes_the_lint_entrypoint() {
    let output = Command::new(env!("CARGO_BIN_EXE_billium-ci"))
        .args(["lint", "--path", "tests/fixtures/amount.rs"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"billium-ci lint: 0 violations\n");
}

#[test]
fn diff_input_reports_a_forbidden_type_with_its_source_line() {
    // AiFina L01 canary, isolated from production scans.
    let path = std::env::temp_dir().join(format!("billium-ci-{}-amount.rs", std::process::id()));
    let file = std::fs::File::create_new(&path).unwrap();
    writeln!(&file, "struct Amount {{\n    minor: f64,\n}}").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_billium-ci"))
        .args(["lint", "--stdin0"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(path.as_os_str().as_encoded_bytes())
        .unwrap();
    stdin.write_all(&[0]).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("line 2: [L01]"));
}

#[test]
fn card_gate_rejects_empty_packages_budget_overrun_and_clippy_errors() {
    assert!(
        Command::new("bash")
            .arg("tests/card_gate.sh")
            .status()
            .unwrap()
            .success()
    );
}
