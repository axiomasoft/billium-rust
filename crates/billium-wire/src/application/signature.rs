use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use billium_core::{JcsError, StrictJson, scan_json_strict};
use billium_ports::{SignatureError, WireSigner, WireVerifier};
use thiserror::Error;

/// The transport header carrying the Ed25519 signature over the full JCS body.
pub const WIRE_SIGNATURE_HEADER: &str = "X-Axioma-Wire-Signature";

/// Failure to produce or authenticate a signed JSON message.
#[derive(Debug, Error)]
pub enum WireError {
    /// The body failed strict scanning or canonicalization.
    #[error(transparent)]
    Json(#[from] JcsError),
    /// Malformed signature header, key identifier or signature encoding.
    #[error("invalid X-Axioma-Wire-Signature header")]
    InvalidHeader,
    /// The key provider could not sign or verify the canonical bytes.
    #[error(transparent)]
    Signature(#[from] SignatureError),
}

fn check_kid(kid: &str) -> Result<(), WireError> {
    if kid.is_empty() || !kid.bytes().all(|b| b.is_ascii_graphic() && b != b';') {
        return Err(WireError::InvalidHeader);
    }
    Ok(())
}

/// Signs the complete strict JSON body and formats the transport header value.
pub fn sign_json(signer: &dyn WireSigner, raw: &[u8]) -> Result<String, WireError> {
    let canonical = scan_json_strict(raw)?.canonical_bytes()?;
    let (kid, signature) = signer.sign(&canonical)?;
    check_kid(kid)?;
    Ok(format!(
        "ed25519;kid={kid};sig={}",
        URL_SAFE_NO_PAD.encode(signature)
    ))
}

/// Authenticates the original body and returns the verified key ID and document.
/// The receiver can decode this same document for scope checks and dispatch.
pub fn verify_json<'h>(
    verifier: &dyn WireVerifier,
    header: &'h str,
    raw: &[u8],
) -> Result<(&'h str, StrictJson), WireError> {
    let (kid, encoded) = header
        .strip_prefix("ed25519;kid=")
        .and_then(|value| value.split_once(";sig="))
        .ok_or(WireError::InvalidHeader)?;
    check_kid(kid)?;
    let mut signature = [0; 64];
    let len = URL_SAFE_NO_PAD
        .decode_slice(encoded, &mut signature)
        .map_err(|_| WireError::InvalidHeader)?;
    if len != signature.len() {
        return Err(WireError::InvalidHeader);
    }
    let body = scan_json_strict(raw)?;
    verifier.verify(kid, &body.canonical_bytes()?, &signature)?;
    Ok((kid, body))
}
