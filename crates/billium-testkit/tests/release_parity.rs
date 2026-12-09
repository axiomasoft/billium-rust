//! Exercise the release entry point with independent Billium source expectations.
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PROFILES: &str = include_str!("../../../conformance/release-compositions.json");

#[test]
fn release_entry_point_replays_profiles_and_historical_digest() {
    let profiles: Value = serde_json::from_str(PROFILES).unwrap();
    let mut cases = Vec::new();
    for profile in profiles["profiles"].as_array().unwrap() {
        let mut ports = profiles["basePorts"].as_array().unwrap().clone();
        if profile["execution"] == true {
            ports.extend_from_slice(profiles["executionPorts"].as_array().unwrap());
        }
        ports.extend_from_slice(profile["ports"].as_array().unwrap());
        cases.push((
            profile["id"].as_str().unwrap(),
            "module.check",
            json!({"profile": profile["id"], "modules": profile["enabled"],
                "ports": ports, "server": profile["server"]}),
            json!({"ok": {"order": profile["expected_order"]}}),
        ));
    }
    cases.extend([
        (
            "remote-without-server",
            "module.check",
            json!({"profile":"remote-billium", "modules":cases[3].2["modules"],
                "ports":cases[3].2["ports"], "server":false}),
            json!({"ok":{"findings":[{"code":"module.composition_required","subject":"server"}]}}),
        ),
        (
            "canon/digest/nested-digest-kept",
            "canon.digest",
            json!({"json_text":r#"{"outer":{"digest":"x","v":1},"digest":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}"#}),
            json!({"ok":{"digest":"sha256:c7ad9f363bb5c778f625bc61b5853da1087920c7cfe86a8ceb7a776112475c0d"}}),
        ),
    ]);
    let start = Instant::now();
    let mut process = Command::new(env!("CARGO_BIN_EXE_billium-conformance"))
        .arg("--release-parity")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = process.stdin.take().unwrap();
    for message in [
        json!({"type":"start","protocol":1}),
        json!({"type":"config","profile":"rust"}),
    ] {
        writeln!(stdin, "{message}").unwrap();
    }
    for (id, op, args, _) in &cases {
        let run = json!({"type":"run","id":id,"given":{},"script":[{"op":op,"args":args}]});
        writeln!(stdin, "{run}").unwrap();
    }
    writeln!(stdin, "{}", json!({"type":"stop"})).unwrap();
    drop(stdin);
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success());
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), cases.len() + 2);
    assert_eq!(replies[0]["spec_rev"], "2027-01");
    assert_eq!(replies[1], json!({"type":"ok"}));
    for (reply, (id, _, _, expected)) in replies[2..].iter().zip(cases) {
        assert_eq!(
            reply,
            &json!({"type":"result","id":id,"outputs":[expected]})
        );
    }
    assert!(start.elapsed() < Duration::from_secs(5));
}
