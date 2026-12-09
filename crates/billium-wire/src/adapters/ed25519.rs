use std::collections::HashMap;

use billium_ports::{SignatureError, WireSigner, WireVerifier};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

/// An installation's active wire signing key.
pub struct Ed25519Signer {
    kid: String,
    key: SigningKey,
}

impl Ed25519Signer {
    /// Binds the wire identifier to a provisioned secret key.
    pub fn new(kid: String, key: SigningKey) -> Self {
        Self { kid, key }
    }
}

impl WireSigner for Ed25519Signer {
    fn sign(&self, canonical: &[u8]) -> Result<(&str, [u8; 64]), SignatureError> {
        Ok((&self.kid, self.key.sign(canonical).to_bytes()))
    }
}

/// Trusted public keys for a receiving installation or seller scope.
pub struct Ed25519Verifier {
    keys: HashMap<String, VerifyingKey>,
}

impl Ed25519Verifier {
    /// Uses the provided key set as the trust store for this verifier.
    pub fn new(keys: HashMap<String, VerifyingKey>) -> Self {
        Self { keys }
    }
}

impl WireVerifier for Ed25519Verifier {
    fn verify(
        &self,
        kid: &str,
        canonical: &[u8],
        signature: &[u8; 64],
    ) -> Result<(), SignatureError> {
        let key = self.keys.get(kid).ok_or(SignatureError::UnknownKey)?;
        key.verify_strict(canonical, &Signature::from_bytes(signature))
            .map_err(|_| SignatureError::InvalidSignature)
    }
}
