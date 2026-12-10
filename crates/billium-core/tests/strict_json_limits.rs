//! Hostile-input limits of the strict JSON ingress used for signatures and digests.
use billium_core::{JcsError, scan_json_strict};

fn objects(depth: usize) -> String {
    format!("{}0{}", r#"{"a":"#.repeat(depth), "}".repeat(depth))
}

fn arrays(depth: usize) -> String {
    format!("{}0{}", "[".repeat(depth), "]".repeat(depth))
}

#[test]
fn object_nesting_stops_at_the_parser_limit() {
    assert!(scan_json_strict(objects(127).as_bytes()).is_ok());
    assert!(matches!(
        scan_json_strict(objects(129).as_bytes()),
        Err(JcsError::NestingLimit)
    ));
}

#[test]
fn deeply_nested_input_is_rejected_without_exhausting_the_stack() {
    // RUSTSEC-2026-0659 class: a megabyte of brackets must fail fast, not recurse.
    let depth = 500_000;
    assert!(matches!(
        scan_json_strict(objects(depth).as_bytes()),
        Err(JcsError::NestingLimit)
    ));
    assert!(matches!(
        scan_json_strict(arrays(depth).as_bytes()),
        Err(JcsError::Json(_))
    ));
    let mixed = format!("{}0{}", r#"[{"a":"#.repeat(depth), "}]".repeat(depth));
    assert!(scan_json_strict(mixed.as_bytes()).is_err());
}

#[test]
fn duplicate_members_are_checked_per_object_at_every_depth() {
    for (raw, duplicate) in [
        (r#"{"a":{"b":1,"b":2}}"#, Some("b")),
        (r#"[{"a":1},{"a":1,"\u0061":2}]"#, Some("a")),
        (r#"{"a":[{"x":1}],"a":2}"#, Some("a")),
        (r#"{"a" :1, "a"	:2}"#, Some("a")),
        (r#"{"a":{"a":1},"b":{"a":1}}"#, None),
        (r#"[{"a":1},{"a":1}]"#, None),
        (r#"{"a":"a","b":"a"}"#, None),
    ] {
        match (scan_json_strict(raw.as_bytes()), duplicate) {
            (Err(JcsError::DuplicateKey(key)), Some(expected)) => {
                assert_eq!(key, expected, "{raw}")
            }
            (Ok(_), None) => {}
            (other, _) => panic!("{raw}: unexpected {other:?}"),
        }
    }
}

#[test]
fn only_plain_safe_integers_are_numbers() {
    for raw in [
        "1e3",
        "1E3",
        "10.0",
        "-0.0",
        "1.",
        "9007199254740992",
        "-9007199254740992",
    ] {
        assert!(
            matches!(
                scan_json_strict(raw.as_bytes()),
                Err(JcsError::InvalidNumber)
            ),
            "{raw}"
        );
    }
    for raw in ["01", "-", "--1", "+1", "0x10"] {
        assert!(scan_json_strict(raw.as_bytes()).is_err(), "{raw}");
    }
    for raw in ["0", "-0", "9007199254740991", "-9007199254740991"] {
        assert!(scan_json_strict(raw.as_bytes()).is_ok(), "{raw}");
    }
}

#[test]
fn bytes_outside_utf8_and_trailing_content_are_rejected() {
    for raw in [
        &b"\"\xff\""[..],
        b"\xef\xbb\xbf{}",
        b"{} {}",
        b"{}\0",
        b"{\"a\":1}x",
        br#"{"a":"\ud800"}"#,
        br#"{"a":1,}"#,
        b"",
    ] {
        assert!(
            scan_json_strict(raw).is_err(),
            "{:?}",
            String::from_utf8_lossy(raw)
        );
    }
}
