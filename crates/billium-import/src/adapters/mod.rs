use crate::{ArchiveScope, HistoryPreview, SignedArchive, domain::Archive};
use crate::{
    HistoryExport,
    application::{canonical, checksum},
};
use billium_core::ProblemCode;
use billium_ports::{WireSigner, WireVerifier};
use billium_wire::verify_json;

/// Verify the original signed bytes with the host's scope-specific source keys.
pub fn verify_archive(
    verifier: &dyn WireVerifier,
    grant: &ArchiveScope,
    signed: &SignedArchive,
) -> Result<HistoryPreview, ProblemCode> {
    let (_, document) = verify_json(verifier, &signed.signature, &signed.bytes)
        .map_err(|_| ProblemCode::AuthUnauthenticated)?;
    let bytes = document
        .canonical_bytes()
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let value: serde_json::Value = document
        .decode()
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    if crate::application::has_secret(&value) {
        return Err(ProblemCode::ValidationInvalid);
    }
    for (section, field) in [("snapshot", "snapshotChecksum"), ("tail", "tailChecksum")] {
        let rows = value.get(section).ok_or(ProblemCode::ValidationInvalid)?;
        if value.get(field).and_then(|v| v.as_str()) != Some(&checksum(&canonical(rows)?)) {
            return Err(ProblemCode::ValidationInvalid);
        }
    }
    let archive: Archive =
        serde_json::from_value(value).map_err(|_| ProblemCode::ValidationInvalid)?;
    if archive.schema != "billium.history.archive.v1" {
        return Err(ProblemCode::ValidationInvalid);
    }
    if &archive.export.scope != grant {
        return Err(ProblemCode::AuthDenied);
    }
    HistoryPreview::build(archive.export, bytes)
}

/// Seal a frozen source selection with JCS checksums and its authorized signing key.
pub fn seal_archive(
    signer: &dyn WireSigner,
    export: HistoryExport,
) -> Result<SignedArchive, ProblemCode> {
    export.validate_manifest()?;
    let archive = Archive {
        schema: "billium.history.archive.v1".into(),
        snapshot_checksum: checksum(&canonical(&export.snapshot)?),
        tail_checksum: checksum(&canonical(&export.tail)?),
        export,
    };
    let bytes = canonical(&archive)?;
    if crate::application::has_secret(
        &serde_json::from_slice(&bytes).map_err(|_| ProblemCode::ValidationInvalid)?,
    ) {
        return Err(ProblemCode::ValidationInvalid);
    }
    let signature =
        billium_wire::sign_json(signer, &bytes).map_err(|_| ProblemCode::AuthUnauthenticated)?;
    Ok(SignedArchive { bytes, signature })
}

mod cutover;
pub use cutover::{VerifiedActivation, VerifiedCutover, verify_cutover};
