use thiserror::Error;

/// Signature failures shared by wire key providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum SignatureError {
    /// No trusted verification key has this identifier.
    #[error("unknown wire key identifier")]
    UnknownKey,
    /// The signature failed verification under the selected key.
    #[error("invalid wire signature")]
    InvalidSignature,
    /// The provider could not access its signing or verification key.
    #[error("wire key unavailable")]
    KeyUnavailable,
}

/// Signs complete RFC 8785 bytes with a configured Ed25519 key.
pub trait WireSigner: Send + Sync {
    /// Returns the identifier of the key actually used and its detached signature.
    fn sign(&self, canonical: &[u8]) -> Result<(&str, [u8; 64]), SignatureError>;
}

/// Verifies canonical bytes with the public key selected by the wire identifier.
pub trait WireVerifier: Send + Sync {
    /// Verifies only under the trusted key registered for `kid`.
    fn verify(
        &self,
        kid: &str,
        canonical: &[u8],
        signature: &[u8; 64],
    ) -> Result<(), SignatureError>;
}
