//! Parity | Billium a3910f4 PHP/Dart callback.json (authentic, wrong-amount)
//! | Same canonical UTF-8 transcript, with the wire Ed25519 header from AiFina e7a9319.
use billium_ports::SignatureError;
use billium_wire::{Ed25519Signer, Ed25519Verifier, WireError, sign_json, verify_json};
use ed25519_dalek::{SigningKey, VerifyingKey};

const BODY: &str = r#"{
    "scope":{"sellerRef":"seller-a","environment":"test","installationRef":"installation-a"},
    "eventRef":"event-a",
    "body":{"operationRef":"operation-a","memo":"Резерв","amountMinor":"100"},
    "audience":"billium.receiver.test",
    "accountRef":"fixture-account-a"
}"#;

// PHP/libsodium: sign callback.json's canonicalUtf8 using keyHex as the Ed25519 seed.
const PUBLIC_KEY: &str = "03a107bff3ce10be1d70dd18e74bc09967e4d6309ba50d5f1ddc8664125531b8";
const HEADER: &str = concat!(
    "ed25519;kid=wire-kid-1;sig=",
    "kehDxa-SDGOW169rjgMS7LwjPyHaOfjp0szYu-ovjurQcjlVIf3VSqCdfsyRJp3N9tmkLk0AzTMq63JC7xIFBw"
);

#[test]
fn callback_signature_smoke() {
    let seed = std::array::from_fn(|i| u8::try_from(i).unwrap());
    let signer = Ed25519Signer::new("wire-kid-1".into(), SigningKey::from_bytes(&seed));
    assert_eq!(sign_json(&signer, BODY.as_bytes()).unwrap(), HEADER);

    let mut public = [0; 32];
    hex::decode_to_slice(PUBLIC_KEY, &mut public).unwrap();
    let verifier = Ed25519Verifier::new(
        [
            (
                "wire-kid-1".into(),
                VerifyingKey::from_bytes(&public).unwrap(),
            ),
            (
                "wire-kid-2".into(),
                SigningKey::from_bytes(&[42; 32]).verifying_key(),
            ),
        ]
        .into(),
    );
    let (kid, body) = verify_json(&verifier, HEADER, BODY.as_bytes()).unwrap();
    assert_eq!(kid, "wire-kid-1");
    let compact = body.canonical_bytes().unwrap();
    assert!(verify_json(&verifier, HEADER, &compact).is_ok());

    let wrong_amount = BODY.replace("\"100\"", "\"101\"");
    let wrong_key = HEADER.replace("wire-kid-1", "wire-kid-2");
    for (header, raw) in [
        (HEADER, wrong_amount.as_bytes()),
        (&wrong_key, BODY.as_bytes()),
    ] {
        assert!(matches!(
            verify_json(&verifier, header, raw),
            Err(WireError::Signature(SignatureError::InvalidSignature))
        ));
    }

    let duplicate = BODY.replace("\"100\"", "\"999\", \"amountMinor\":\"100\"");
    assert!(matches!(
        verify_json(&verifier, HEADER, duplicate.as_bytes()),
        Err(WireError::Json(_))
    ));
}

#[test]
fn scoped_rotation_accepts_both_keys_during_overlap_and_retires_the_old_key() {
    let previous = SigningKey::from_bytes(&[1; 32]);
    let current = SigningKey::from_bytes(&[2; 32]);
    let old = ("old".to_owned(), previous.verifying_key());
    let new = ("new".to_owned(), current.verifying_key());
    let overlap = Ed25519Verifier::new([old.clone(), new.clone()].into());
    let rotated = Ed25519Verifier::new([new.clone()].into());
    let other_scope = Ed25519Verifier::new([(new.0.clone(), old.1)].into());
    let sign = |kid, key| sign_json(&Ed25519Signer::new(kid, key), BODY.as_bytes()).unwrap();
    let old_header = sign(old.0, previous);
    let new_header = sign(new.0, current);
    for header in [&old_header, &new_header, &old_header] {
        assert!(verify_json(&overlap, header, BODY.as_bytes()).is_ok());
    }
    assert!(verify_json(&rotated, &new_header, BODY.as_bytes()).is_ok());
    assert!(matches!(
        verify_json(&rotated, &old_header, BODY.as_bytes()),
        Err(WireError::Signature(SignatureError::UnknownKey))
    ));
    for (trust, body) in [
        (&other_scope, BODY.to_owned()),
        (&rotated, BODY.replace("seller-a", "seller-b")),
    ] {
        assert!(matches!(
            verify_json(trust, &new_header, body.as_bytes()),
            Err(WireError::Signature(SignatureError::InvalidSignature))
        ));
    }
}
