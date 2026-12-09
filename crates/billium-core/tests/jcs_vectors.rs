//! AiFina e7a9319, rfc8785_440_vectors_test, through Billium's wire ingress.
use billium_core::{JcsError, scan_json_strict};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const SAFE: i64 = (1 << 53) - 1;
const SEAMS: &str =
    include_str!("../../../plan/materials/schemas/rfc8785-jcs-and-source-fact-ref-vectors.json");

fn canonical(raw: &str) -> Result<Vec<u8>, JcsError> {
    scan_json_strict(raw.as_bytes())?.canonical_bytes()
}

#[test]
fn pinned_integer_profile_corpus() {
    let mut count = 0;
    let mut accept = |raw: String, expected: String| {
        assert_eq!(canonical(&raw).unwrap(), expected.as_bytes(), "{raw}");
        assert_eq!(canonical(&expected).unwrap(), expected.as_bytes());
        count += 1;
    };
    for byte in 0..32 {
        let escape = match byte {
            8 => r"\b".into(),
            9 => r"\t".into(),
            10 => r"\n".into(),
            12 => r"\f".into(),
            13 => r"\r".into(),
            _ => format!(r"\u{byte:04x}"),
        };
        accept(format!(r#""\u{byte:04X}""#), format!(r#""{escape}""#));
    }
    for i in 0..64 {
        let [supp, pua, high] =
            [0x1F600 + i, 0xE000 + i, 0xFE00 + i % 16].map(|n| char::from_u32(n).unwrap());
        accept(
            format!(r#"{{"{high}":3,"{pua}":2,"{supp}":1,"z":0}}"#),
            format!(r#"{{"z":0,"{supp}":1,"{pua}":2,"{high}":3}}"#),
        );
    }
    for exp in 0..53 {
        let power = 1_i64 << exp;
        for n in [power, -power] {
            let a = n - i64::from(n > 0);
            accept(
                format!(r#"{{"b":{n},"a":{a}}}"#),
                format!(r#"{{"a":{a},"b":{n}}}"#),
            );
        }
    }
    for n in [
        0,
        1,
        -1,
        10,
        -10,
        99,
        -99,
        100,
        -100,
        999999,
        -999999,
        1000000000,
        -1000000000,
        i64::from(i32::MAX),
        i64::from(i32::MIN),
        SAFE,
        -SAFE,
        SAFE - 1,
        1 - SAFE,
        42,
        -42,
        12345678901234,
    ] {
        accept(
            format!("[ {n}, 0, true, false, null ]"),
            format!("[{n},0,true,false,null]"),
        );
    }
    for i in 0..100 {
        let nested = json!({"я":format!("Строка №{i} / путь \"a\\b\""),"a":{"z":[],"0":{},"10":i,"2":[true,false,null]},
            "e_nfc":"é","e_nfd":"e\u{301}","":format!("v{i}")});
        accept(
            nested.to_string(),
            format!(
                r#"{{"":"v{i}","a":{{"0":{{}},"10":{i},"2":[true,false,null],"z":[]}},"e_nfc":"é","e_nfd":"é","я":"Строка №{i} / путь \"a\\b\""}}"#
            ),
        );
    }
    for i in 0..80 {
        accept(
            format!(r#"{{"k{i}_":3,"k{i}0":2,"k{i}":1}}"#),
            format!(r#"{{"k{i}":1,"k{i}0":2,"k{i}_":3}}"#),
        );
    }
    for delta in 1..=9 {
        for n in [SAFE + delta, -SAFE - delta] {
            assert!(matches!(
                scan_json_strict(format!(r#"{{"x":{n}}}"#).as_bytes()),
                Err(JcsError::InvalidNumber)
            ));
            count += 1;
        }
    }
    for i in 0..6 {
        for raw in [
            format!(r#"{{"k{i}":1,"k{i}":2}}"#),
            format!(r#"{{"f{i}":{i}.25}}"#),
            format!(r#"{{"s{i}":"\ud80{i}"}}"#),
        ] {
            assert!(scan_json_strict(raw.as_bytes()).is_err(), "{raw}");
            count += 1;
        }
    }
    assert_eq!(count, 440);
}

#[test]
fn pinned_seam_bytes_and_digests() {
    let suite: Value = serde_json::from_str(SEAMS).unwrap();
    let vectors = suite["vectors"].as_array().unwrap();
    assert_eq!(vectors.len(), 10);
    for v in vectors {
        let id = v["vectorId"].as_str().unwrap();
        if v["expectedOutcome"] == "REJECT" {
            for input in v["invalidInputsJsonText"].as_array().unwrap() {
                assert!(
                    scan_json_strict(input.as_str().unwrap().as_bytes()).is_err(),
                    "{id}"
                );
            }
            continue;
        }
        let bytes = if let Some(raw) = v["inputJsonText"].as_str() {
            if id == "JCS-NEGATIVE-ZERO-NORMALIZATION-004" {
                assert!(matches!(
                    scan_json_strict(raw.as_bytes()),
                    Err(JcsError::InvalidNumber)
                ));
                assert_eq!(canonical("-0").unwrap(), b"0");
                serde_json_canonicalizer::to_vec(&serde_json::from_str::<Value>(raw).unwrap())
                    .unwrap()
            } else {
                canonical(raw).unwrap()
            }
        } else if let Some(tuple) = v.get("sourceFactKeyTuple") {
            for (input, expected, digest) in [
                (tuple, "expectedSourceFactTupleJcs", "expectedSourceFactRef"),
                (
                    &v["envelopeWithoutRootDigest"],
                    "expectedEnvelopeJcs",
                    "expectedEnvelopeDigest",
                ),
            ] {
                let bytes = canonical(&input.to_string()).unwrap();
                assert_eq!(bytes, v[expected].as_str().unwrap().as_bytes(), "{id}");
                assert_eq!(
                    format!("sha256:{:x}", Sha256::digest(bytes)),
                    v[digest],
                    "{id}"
                );
            }
            continue;
        } else {
            canonical(&v["stepKeyTuple"].to_string()).unwrap()
        };
        assert_eq!(
            bytes,
            v["expectedCanonicalJcs"].as_str().unwrap().as_bytes(),
            "{id}"
        );
        let sha = format!("{:x}", Sha256::digest(&bytes));
        assert_eq!(sha, v["expectedSha256"], "{id}");
        if let Some(key) = v.get("expectedPrefixedIdempotencyKey") {
            assert_eq!(format!("agt_step_{sha}"), *key);
        }
    }
}
