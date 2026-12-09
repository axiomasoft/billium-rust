use crate::{
    CutoverScope, WriterSession,
    domain::cutover::{CutoverPlan, CutoverProof, ProofKind},
};
use billium_core::{ProblemCode, UtcTimestamp, scan_json_strict};
use billium_ports::WireVerifier;
use billium_wire::verify_json;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedProof {
    document: Box<serde_json::value::RawValue>,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Packet {
    plan: Box<serde_json::value::RawValue>,
    freeze: SignedProof,
    activation: Option<ActivationPacket>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivationPacket {
    retirement: SignedProof,
    certificate: SignedProof,
}

/// Verified, scope-bound evidence for sealing or activating a local writer.
pub struct VerifiedCutover {
    plan: CutoverPlan,
    plan_digest: String,
    freeze_digest: String,
    activation: Option<VerifiedActivation>,
    expires_at: UtcTimestamp,
}

/// Digests of the verified retirement proof and activation certificate.
pub struct VerifiedActivation {
    /// Retirement proof digest.
    pub retirement_digest: String,
    /// Activation certificate digest, used as the new session's certificate reference.
    pub certificate_digest: String,
}

impl VerifiedCutover {
    /// Source session covered by all proofs.
    pub fn source(&self) -> &WriterSession {
        &self.plan.source
    }

    /// Target session covered by all proofs.
    pub fn target(&self) -> &WriterSession {
        &self.plan.target
    }

    /// JCS digest of the common plan.
    pub fn plan_digest(&self) -> &str {
        &self.plan_digest
    }

    /// JCS digest of the source freeze certificate.
    pub fn freeze_digest(&self) -> &str {
        &self.freeze_digest
    }

    /// Retirement and activation evidence if the packet requests activation.
    pub fn activation(&self) -> Option<&VerifiedActivation> {
        self.activation.as_ref()
    }

    /// Earliest expiry across all proofs in the packet.
    pub fn expires_at(&self) -> UtcTimestamp {
        self.expires_at
    }
}

fn proof(
    signed: SignedProof,
    verifier: &dyn WireVerifier,
    kind: ProofKind,
    plan_digest: &str,
) -> Result<(CutoverProof, String), ProblemCode> {
    let (_, document) = verify_json(
        verifier,
        &signed.signature,
        signed.document.get().as_bytes(),
    )
    .map_err(|_| ProblemCode::AuthUnauthenticated)?;
    let digest = document
        .envelope_digest("")
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let claims: CutoverProof = document
        .decode()
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    if claims.kind != kind || claims.plan_digest != plan_digest {
        return Err(ProblemCode::AuthDenied);
    }
    Ok((claims, digest))
}

/// Authenticate the independent host proofs, preserving their original JSON for strict scanning.
pub fn verify_cutover(
    raw: &[u8],
    scope: &CutoverScope,
    source: &dyn WireVerifier,
    authority: &dyn WireVerifier,
) -> Result<VerifiedCutover, ProblemCode> {
    scan_json_strict(raw).map_err(|_| ProblemCode::ValidationInvalid)?;
    let packet: Packet = serde_json::from_slice(raw).map_err(|_| ProblemCode::ValidationInvalid)?;
    let plan = scan_json_strict(packet.plan.get().as_bytes())
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let plan_digest = plan
        .envelope_digest("")
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let plan: CutoverPlan = plan.decode().map_err(|_| ProblemCode::ValidationInvalid)?;
    if &plan.scope != scope {
        return Err(ProblemCode::AuthDenied);
    }
    let (freeze, freeze_digest) = proof(
        packet.freeze,
        source,
        ProofKind::SourceFreezeCertificate,
        &plan_digest,
    )?;
    plan.validate()?;
    let mut expires_at = freeze.expires_at;
    let activation = if let Some(packet) = packet.activation {
        let (retired, retirement_digest) = proof(
            packet.retirement,
            source,
            ProofKind::RetirementProof,
            &plan_digest,
        )?;
        let (activated, certificate_digest) = proof(
            packet.certificate,
            authority,
            ProofKind::ActivationCertificate,
            &plan_digest,
        )?;
        for expiry in [retired.expires_at, activated.expires_at] {
            if expiry.inner() < expires_at.inner() {
                expires_at = expiry;
            }
        }
        Some(VerifiedActivation {
            retirement_digest,
            certificate_digest,
        })
    } else {
        None
    };
    Ok(VerifiedCutover {
        plan,
        plan_digest,
        freeze_digest,
        activation,
        expires_at,
    })
}
