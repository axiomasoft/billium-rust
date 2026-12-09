//! Replay the upstream vector through the same executable used by PHP/Dart parity.
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

const VECTOR: &str =
    include_str!("../../../conformance/vectors/money/bounds/parse-rub-above-2p53.json");

#[test]
fn money_above_safe_integer_roundtrips_through_json_lines() {
    let vector: Value = serde_json::from_str(VECTOR).expect("upstream vector");
    let mut child = Command::new(env!("CARGO_BIN_EXE_billium-conformance"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start adapter");
    let mut input = child.stdin.take().expect("adapter stdin");
    for message in [
        json!({"type": "start", "protocol": 1}),
        json!({"type": "config", "profile": "rust"}),
        json!({"type": "run", "id": vector["id"], "given": vector["given"], "script": vector["script"]}),
        json!({"type": "stop"}),
    ] {
        writeln!(input, "{message}").expect("write JSON line");
    }
    drop(input);
    let output = child.wait_with_output().expect("wait for stop");
    assert!(output.status.success());
    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .expect("UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON line"))
        .collect();
    assert_eq!(
        lines,
        [
            json!({"type":"ready", "adapter":"rust", "spec_rev":"2027-01", "ops":["money.parse","money.format"]}),
            json!({"type":"ok"}),
            json!({"type":"result", "id": vector["id"], "outputs": vector["expect"]}),
        ]
    );
}
