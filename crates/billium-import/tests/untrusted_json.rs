//! Untrusted JSON ingress with serde_json's `raw_value` feature enabled.
//!
//! This crate enables `raw_value`, and Cargo unifies the feature for every
//! crate in the server binary. RUSTSEC-2026-0650 let a body nest the private
//! RawValue marker to bypass the recursion limit before any signature check.

use billium_core::scan_json_strict;

fn nested_raw_value_marker(layers: usize) -> String {
    let mut nested = "1".to_owned();
    for _ in 0..layers {
        let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120))
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");
        nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
    }
    nested
}

#[test]
fn private_raw_value_marker_cannot_bypass_the_recursion_limit() {
    // Before serde_json 1.0.157 this payload aborted the process with a stack
    // overflow. The fixed parser counts the marker's nesting and rejects it.
    let body = nested_raw_value_marker(64);
    assert!(scan_json_strict(body.as_bytes()).is_err());
}
