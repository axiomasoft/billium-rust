//! Malformed X-Axioma-Wire-Signature headers fail closed before any key lookup.
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use billium_ports::{SignatureError, WireSigner};
use billium_wire::{Ed25519Signer, Ed25519Verifier, WireError, sign_json, verify_json};
use ed25519_dalek::SigningKey;

const BODY: &[u8] = br#"{"eventRef":"event-a","amountMinor":"100"}"#;

fn fixture() -> Result<(Ed25519Verifier, String), WireError> {
    let key = SigningKey::from_bytes(&[7; 32]);
    let verifier = Ed25519Verifier::new([("kid-1".to_owned(), key.verifying_key())].into());
    let header = sign_json(&Ed25519Signer::new("kid-1".into(), key), BODY)?;
    Ok((verifier, header))
}

fn rejects_header(verifier: &Ed25519Verifier, header: &str) {
    assert!(
        matches!(
            verify_json(verifier, header, BODY),
            Err(WireError::InvalidHeader)
        ),
        "accepted or misclassified header {header:?}"
    );
}

#[test]
fn the_signed_header_has_the_documented_shape() {
    let (verifier, header) = fixture().unwrap();
    let encoded = header.strip_prefix("ed25519;kid=kid-1;sig=").unwrap();
    assert_eq!(URL_SAFE_NO_PAD.decode(encoded).unwrap().len(), 64);
    assert_eq!(verify_json(&verifier, &header, BODY).unwrap().0, "kid-1");
}

#[test]
fn scheme_parameters_and_key_ids_are_matched_exactly() {
    let (verifier, header) = fixture().unwrap();
    let sig = header.rsplit_once(";sig=").unwrap().1;
    for malformed in [
        String::new(),
        format!("Ed25519;kid=kid-1;sig={sig}"),
        format!("ed25519 ;kid=kid-1;sig={sig}"),
        format!("ed25519;sig={sig};kid=kid-1"),
        format!("ed25519;kid=kid-1;signature={sig}"),
        format!("ed25519;kid=;sig={sig}"),
        format!("ed25519;kid=kid 1;sig={sig}"),
        format!("ed25519;kid=kid-1\t;sig={sig}"),
        format!("ed25519;kid=kid-ключ;sig={sig}"),
        format!("ed25519;kid=kid-1;sig={sig};sig={sig}"),
        format!("ed25519;kid=kid-1;sig={sig};alg=none"),
        format!("ed25519;kid=kid-1;sig={sig} "),
        "ed25519;kid=kid-1".to_owned(),
    ] {
        rejects_header(&verifier, &malformed);
    }
}

#[test]
fn only_one_canonical_unpadded_url_safe_encoding_is_accepted() {
    let (verifier, header) = fixture().unwrap();
    let (prefix, sig) = header.rsplit_once(";sig=").unwrap();
    let raw = URL_SAFE_NO_PAD.decode(sig).unwrap();
    let standard = base64::engine::general_purpose::STANDARD.encode(&raw);
    // 64 bytes leave 4 unused bits in the last character; any other value is the same
    // signature in a second spelling and must not verify.
    let last = sig.chars().last().unwrap();
    let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let index = alphabet.find(last).unwrap();
    let malleable = alphabet.chars().nth(index ^ 1).unwrap();
    for encoded in [
        standard.clone(),
        standard.trim_end_matches('=').to_owned(),
        format!("{sig}=="),
        format!("{}{malleable}", &sig[..sig.len() - 1]),
        URL_SAFE_NO_PAD.encode(&raw[..63]),
        URL_SAFE_NO_PAD.encode([raw.as_slice(), &[0]].concat()),
        String::new(),
    ] {
        if encoded == sig {
            continue;
        }
        rejects_header(&verifier, &format!("{prefix};sig={encoded}"));
    }
}

#[test]
fn a_well_formed_header_for_an_unknown_key_is_a_signature_error() {
    let (verifier, header) = fixture().unwrap();
    let unknown = header.replace("kid=kid-1", "kid=kid-2");
    assert!(matches!(
        verify_json(&verifier, &unknown, BODY),
        Err(WireError::Signature(SignatureError::UnknownKey))
    ));
}

#[test]
fn bodies_that_fail_strict_json_are_rejected_even_with_a_valid_header() {
    let (verifier, header) = fixture().unwrap();
    for body in [
        &br#"{"eventRef":"event-a","amountMinor":"100""#[..],
        br#"{"eventRef":"event-a","amountMinor":"100","amountMinor":"100"}"#,
        b"",
    ] {
        assert!(matches!(
            verify_json(&verifier, &header, body),
            Err(WireError::Json(_))
        ));
    }
}

struct FixedKid(&'static str);

impl WireSigner for FixedKid {
    fn sign(&self, _canonical: &[u8]) -> Result<(&str, [u8; 64]), SignatureError> {
        Ok((self.0, [0; 64]))
    }
}

#[test]
fn signers_cannot_emit_a_key_id_that_breaks_the_header_grammar() {
    for kid in ["", "kid;sig=forged", "kid 1", "kid\n1"] {
        assert!(matches!(
            sign_json(&FixedKid(kid), BODY),
            Err(WireError::InvalidHeader)
        ));
    }
    assert!(
        sign_json(&FixedKid("kid-1"), BODY)
            .unwrap()
            .starts_with("ed25519;kid=kid-1;sig=")
    );
}
