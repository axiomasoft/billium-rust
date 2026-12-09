//! Parity | Billium a3910f4 PHP/Dart Codec, Money and ProblemCode | revision 2027-01.
//! FinBridge 009 | PHP/Dart/Rust agree on digest, string BIGINT and exact minor units.
//! All 31 HTTP and receipt policies match the pinned server and client registries.
use billium_core::{DecimalId, MoneyWire, ProblemCode, ProblemDetails, scan_json_strict};
use serde::Deserialize;
use serde_json::{Value, json};

const SEAMS: &str =
    include_str!("../../../plan/materials/schemas/rfc8785-jcs-and-source-fact-ref-vectors.json");
const CODES: &str =
    include_str!("../../../contracts/reference/billium/specs/versions/0.3.0/problem-codes.json");
const OPENAPI: &str =
    include_str!("../../../contracts/reference/billium/specs/server/openapi.v1.json");

#[test]
fn finbridge_fact_public_codec_smoke() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fact {
        cursor_seq: DecimalId,
        billium_legal_doc_id: DecimalId,
        money: MoneyWire,
    }

    let suite: Value = serde_json::from_str(SEAMS).unwrap();
    let vector = suite["vectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["vectorId"] == "JCS-FINBRIDGE-SOURCE-FACT-REF-009")
        .unwrap();
    let mut envelope = vector["envelopeWithoutRootDigest"].clone();
    let unsigned = serde_json::to_vec(&envelope).unwrap();
    assert_eq!(
        scan_json_strict(&unsigned)
            .unwrap()
            .canonical_bytes()
            .unwrap(),
        vector["expectedEnvelopeJcs"].as_str().unwrap().as_bytes()
    );

    envelope["digest"] = vector["expectedEnvelopeDigest"].clone();
    let body = serde_json::to_vec(&envelope).unwrap();
    let checked = scan_json_strict(&body).unwrap();
    let digest = checked.envelope_digest("digest").unwrap();
    assert_eq!(digest, vector["expectedEnvelopeDigest"]);
    let fact: Fact = checked.decode().unwrap();
    assert_eq!(
        serde_json::to_value(fact.cursor_seq).unwrap(),
        json!("10450")
    );
    assert_eq!(
        serde_json::to_value(fact.billium_legal_doc_id).unwrap(),
        json!("9007199254741299")
    );
    assert_eq!(fact.money.0.minor.to_string(), vector["expectedMinorUnits"]);
    assert_eq!(serde_json::to_value(fact.money).unwrap(), envelope["money"]);
}

#[test]
fn nested_digest_kept_and_original_members_scanned_before_exclusion() {
    // Billium canon/digest/nested-digest-kept, BC-ID-12.
    let json = br#"{"outer":{"digest":"x","v":1},"digest":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}"#;
    assert_eq!(
        scan_json_strict(json)
            .unwrap()
            .envelope_digest("digest")
            .unwrap(),
        "sha256:c7ad9f363bb5c778f625bc61b5853da1087920c7cfe86a8ceb7a776112475c0d"
    );
    assert!(scan_json_strict(br#"{"digest":{"id":1,"\u0069d":2}}"#).is_err());
    assert!(scan_json_strict(br#"{"digest":9007199254740992}"#).is_err());
}

#[test]
fn legacy_and_finbridge_amounts_follow_their_currency_scale() {
    // Billium money/bounds/parse-rub-int64-max (BC-MW-08/09/10).
    let max = br#"{"amount":"92233720368547758.07","currency":"RUB"}"#;
    let money = MoneyWire::parse_legacy(max).unwrap();
    assert_eq!(money.0.minor, i64::MAX);
    assert_eq!(serde_json::to_vec(&money).unwrap(), max);
    assert_eq!(
        MoneyWire::parse_legacy(br#"{"amount":"92233720368547758.08","currency":"RUB"}"#),
        Err(ProblemCode::ValidationInvalid)
    );
    let redelivery = br#"{"currency":"RUB","amount":"146400.0"}"#;
    assert_eq!(
        MoneyWire::parse_legacy(redelivery),
        Err(ProblemCode::MoneyScaleInvalid)
    );
    assert_eq!(
        MoneyWire::parse_finbridge(redelivery).unwrap().0.minor,
        14_640_000
    );
    assert_eq!(
        MoneyWire::parse_finbridge(br#"{"amount":"0.001","currency":"RUB"}"#),
        Err(ProblemCode::MoneyScaleInvalid)
    );
    assert_eq!(
        MoneyWire::parse_legacy(br#"{"amount":1.5,"currency":"RUB"}"#),
        Err(ProblemCode::MoneyScaleInvalid)
    );
    assert_eq!(
        MoneyWire::parse_legacy(br#"{"amount":1..5,"currency":"RUB"}"#),
        Err(ProblemCode::ValidationInvalid)
    );
    assert!(serde_json::from_str::<MoneyWire>(r#"["1.00","RUB"]"#).is_err());
}

#[test]
fn all_legacy_problem_responses_match_the_server_and_client_registries() {
    let codes: Vec<Value> = serde_json::from_str(CODES).unwrap();
    let openapi: Value = serde_json::from_str(OPENAPI).unwrap();
    let statuses = openapi["x-billium-problem-http"].as_object().unwrap();
    assert_eq!((codes.len(), statuses.len()), (31, 31));
    for entry in codes {
        let wire = entry["code"].as_str().unwrap();
        let code: ProblemCode = serde_json::from_value(entry["code"].clone()).unwrap();
        let actual = serde_json::to_value(ProblemDetails::from(code)).unwrap();
        assert_eq!(
            actual,
            json!({
                "code": wire, "title": wire, "status": statuses[wire],
                "category": entry["category"], "receipt": entry["receipt"],
                "sameKey": entry["sameKey"], "retryable": entry["retryable"],
            })
        );
    }
}
