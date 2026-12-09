#![cfg(test)]

//! Cross-runtime golden envelopes through the production projector and signer.
use std::collections::{BTreeSet, HashMap};

use billium_core::scan_json_strict;
use billium_finbridge::{FactProjector, FactType};
use billium_wire::{Ed25519Signer, Ed25519Verifier, verify_json};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

const EXAMPLES: &[u8] = include_bytes!("../../../contracts/finbridge/fact_v1_examples.json");
const VECTORS: &[u8] =
    include_bytes!("../../../plan/materials/schemas/rfc8785-jcs-and-source-fact-ref-vectors.json");

fn draft(envelope: &Value) -> Value {
    let mut fields = envelope.as_object().unwrap().clone();
    for field in ["schema", "sourceFactRef", "digest"] {
        fields.remove(field);
    }
    Value::Object(fields)
}

#[test]
fn ten_donor_envelopes_pass_both_registered_contracts() {
    let projector = FactProjector::new().unwrap();
    let mut kinds = BTreeSet::new();
    for example in serde_json::from_slice::<Vec<Value>>(EXAMPLES).unwrap() {
        let projected = projector
            .project(&serde_json::to_vec(&draft(&example)).unwrap())
            .unwrap();
        let golden = scan_json_strict(&serde_json::to_vec(&example).unwrap()).unwrap();
        assert_eq!(
            projected.canonical_bytes(),
            golden.canonical_bytes().unwrap()
        );
        assert!(kinds.insert(example["factType"].as_str().unwrap().to_owned()));
    }
    assert_eq!(kinds.len(), 10);
}

#[test]
fn invoice_matches_vector_and_authenticates_the_complete_envelope() {
    let vectors: Value = serde_json::from_slice(VECTORS).unwrap();
    let invoice = vectors["vectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["vectorId"] == "JCS-FINBRIDGE-SOURCE-FACT-REF-009")
        .unwrap();
    let projector = FactProjector::new().unwrap();
    let projected = projector
        .project(&serde_json::to_vec(&draft(&invoice["envelopeWithoutRootDigest"])).unwrap())
        .unwrap();
    assert_eq!(projected.fact_type(), FactType::InvoiceIssued);
    assert_eq!(
        projected.source_fact_ref(),
        invoice["expectedSourceFactRef"]
    );
    assert_eq!(projected.digest(), invoice["expectedEnvelopeDigest"]);
    assert_eq!(
        projected.economic_content_sha256(),
        invoice["expectedEconomicContentSha256"]
    );

    let key = SigningKey::from_bytes(&[13; 32]);
    let verifier = Ed25519Verifier::new(HashMap::from([("billing".into(), key.verifying_key())]));
    let header = projected
        .signature(&Ed25519Signer::new("billing".into(), key))
        .unwrap();
    let (_, signed) = verify_json(&verifier, &header, projected.canonical_bytes()).unwrap();
    let mut envelope: Value = signed.decode().unwrap();
    assert_eq!(
        envelope.as_object_mut().unwrap().remove("digest"),
        Some(json!(projected.digest()))
    );
    let unsigned = scan_json_strict(&serde_json::to_vec(&envelope).unwrap()).unwrap();
    assert_eq!(
        unsigned.canonical_bytes().unwrap(),
        invoice["expectedEnvelopeJcs"].as_str().unwrap().as_bytes()
    );
}

#[path = "support/inbox.rs"]
mod inbox;

#[test]
fn vector_009_reexport_preserves_the_original_and_parks_changed_economics()
-> Result<(), Box<dyn std::error::Error>> {
    let vectors: Value = serde_json::from_slice(VECTORS).unwrap();
    let v = vectors["vectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["vectorId"] == "JCS-FINBRIDGE-SOURCE-FACT-REF-009")
        .unwrap();
    let original = draft(&v["envelopeWithoutRootDigest"]);
    let projector = FactProjector::new().unwrap();
    let project = |d: &Value| projector.project(d.to_string().as_bytes()).unwrap();
    let first = project(&original);
    let mut inbox = inbox::Inbox::default();
    assert_eq!(
        inbox.ingest(&projector, first.canonical_bytes())?,
        "applied"
    );
    let r = &v["redeliveredAtCursor99012"];
    let mut redelivery = original.clone();
    for field in ["cursorSeq", "specRevision", "occurredAt"] {
        redelivery[field] = r[field].clone();
    }
    redelivery["money"]["amount"] = r["moneyAmount"].clone();
    let replay = project(&redelivery);
    assert_eq!(replay.digest(), r["expectedNewEnvelopeDigest"]);
    assert_eq!(
        replay.source_fact_ref(),
        r["expectedSourceFactRefUnchanged"]
    );
    assert_eq!(
        replay.economic_content_sha256(),
        r["expectedEconomicContentSha256Unchanged"]
    );
    assert_eq!(
        inbox.ingest(&projector, replay.canonical_bytes())?,
        r["expectedIngestOutcome"]
    );
    let c = &v["conflictingPayloadSameFactRefAtCursor99013"];
    let mut changed = original;
    changed["cursorSeq"] = c["cursorSeq"].clone();
    changed["money"]["amount"] = c["mutatedMoneyAmount"].clone();
    let conflict = project(&changed);
    assert_eq!(conflict.digest(), c["expectedValidEnvelopeDigest"]);
    assert_eq!(
        conflict.source_fact_ref(),
        c["expectedSourceFactRefUnchanged"]
    );
    assert_eq!(
        conflict.economic_content_sha256(),
        c["expectedConflictingEconomicContentSha256"]
    );
    assert_eq!(
        inbox.ingest(&projector, conflict.canonical_bytes())?,
        c["expectedQuarantineReasonCode"]
    );
    assert_eq!(inbox.quarantine, [conflict.canonical_bytes()]);
    assert_eq!(inbox.accepted.len(), 1);
    assert_eq!(
        inbox.accepted[first.source_fact_ref()].1,
        first.canonical_bytes()
    );
    Ok(())
}
