use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use billium_core::{PrefixedUlid, ProblemCode, scan_json_strict};
use billium_ports::{WireSigner, WireVerifier};
use billium_wire::{sign_json, verify_json};
use serde::{Deserialize, Serialize};

use super::canonical;
use crate::{FeedBootstrap, FeedCursor, FeedFilter, FeedPosition, FeedRef, FeedScope};

const CURSOR_SCHEMA: &str = "billium.feed.cursor.v1";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Claims {
    schema: String,
    tenant: PrefixedUlid,
    reference: FeedRef,
    position: FeedPosition,
    lease_ref: Option<PrefixedUlid>,
}

/// Issue a scope-bound Ed25519(JCS) cursor under the host's feed signing key.
pub fn issue_feed_cursor(
    signer: &dyn WireSigner,
    tenant: &PrefixedUlid,
    reference: &FeedRef,
    position: FeedPosition,
    lease_ref: Option<PrefixedUlid>,
) -> Result<FeedCursor, ProblemCode> {
    let body = canonical(&Claims {
        schema: CURSOR_SCHEMA.into(),
        tenant: tenant.clone(),
        reference: reference.clone(),
        position,
        lease_ref,
    })?;
    let signature =
        sign_json(signer, body.as_bytes()).map_err(|_| ProblemCode::LookupUnavailable)?;
    let token = format!("{}.{}", URL_SAFE_NO_PAD.encode(body), signature);
    Ok(FeedCursor { token, position })
}

/// Authenticate a cursor and recover its position and optional bootstrap lease.
pub fn verify_feed_cursor(
    verifier: &dyn WireVerifier,
    tenant: &PrefixedUlid,
    reference: &FeedRef,
    token: &str,
) -> Result<(FeedPosition, Option<PrefixedUlid>), ProblemCode> {
    let invalid = ProblemCode::ValidationInvalid;
    if token.len() > 4096 {
        return Err(invalid);
    }
    let (body, signature) = token.split_once('.').ok_or(invalid)?;
    let body = URL_SAFE_NO_PAD.decode(body).map_err(|_| invalid)?;
    let (_, document) = verify_json(verifier, signature, &body).map_err(|_| invalid)?;
    let claims: Claims = document.decode().map_err(|_| invalid)?;
    if claims.schema != CURSOR_SCHEMA || claims.tenant != *tenant || claims.reference != *reference
    {
        return Err(ProblemCode::RecoveryRequired);
    }
    Ok((claims.position, claims.lease_ref))
}

fn digest(value: &impl Serialize, excluded: &str) -> Result<String, ProblemCode> {
    let bytes = serde_json::to_vec(value).map_err(|_| ProblemCode::ValidationInvalid)?;
    scan_json_strict(&bytes)
        .and_then(|document| document.envelope_digest(excluded))
        .map_err(|_| ProblemCode::ValidationInvalid)
}

/// PHP EventFeedReader selection digest. The body includes the normalized filters and scope.
pub fn feed_selection_digest(
    scope: &FeedScope,
    filter: &FeedFilter,
) -> Result<String, ProblemCode> {
    #[derive(Serialize)]
    struct Selection<'a> {
        scope: &'a FeedScope,
        #[serde(flatten)]
        filter: &'a FeedFilter,
    }
    digest(&Selection { scope, filter }, "digest")
}

impl FeedBootstrap {
    /// Digest binding the snapshot bytes to the selection, lease and cursor.
    pub fn digest(&self) -> Result<String, ProblemCode> {
        digest(self, "snapshotDigest")
    }
}
