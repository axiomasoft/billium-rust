use billium_core::{ProblemCode, scan_json_strict};
use serde_json::json;

use crate::{JsonObject, ModuleManifest};

const REVISION: &str = "2026-12";
// SHA-256 of specs/versions/0.2.0/revision.lock.json at Billium a3910f4.
const SPEC_HASH: &str = "sha256:852f019a75f61652efc119060941dd71e1c67bfea3509aca47778bd5a48400a2";

/// Compose the capabilities.v2 document for the embedded commercial entry point.
pub fn commercial_capabilities(
    installation: &str,
    environment: &str,
    accepting_modules: &[String],
    supports_per_unit_v2: bool,
) -> Result<JsonObject, ProblemCode> {
    let manifest = ModuleManifest::packaged()?;
    let mut versions = std::collections::BTreeMap::new();
    for module in accepting_modules {
        let version = manifest
            .api_version(module)
            .ok_or(ProblemCode::ModuleUnavailable)?;
        versions.insert(module.as_str(), version.to_string());
    }
    let modules: Vec<_> = versions
        .iter()
        .map(|(module, version)| {
            json!({
                "module": module, "apiVersion": version,
            })
        })
        .collect();
    let usage = versions.contains_key("usage");
    let rating = versions.contains_key("rating");
    let receipt = versions.contains_key("platform");
    let ingress = if usage { vec!["usage.fact.v2"] } else { vec![] };
    let responses = if usage {
        vec!["usage.receipt.v2"]
    } else {
        vec![]
    };
    let units = if usage { vec!["token"] } else { vec![] };
    let strategies = if rating && supports_per_unit_v2 {
        vec!["per_unit@2"]
    } else {
        vec![]
    };
    let mut body = json!({
        "schema": "billium.capabilities.v2",
        "installationRef": installation,
        "environment": environment,
        "specRevision": REVISION,
        "specHash": SPEC_HASH,
        "supportedSpecRevisions": [{"revision": REVISION, "specHash": SPEC_HASH}],
        "supportedUnits": units,
        "usageIngressSchemas": ingress,
        "ratingStrategyVersions": strategies,
        "enabledModules": modules,
        "moduleApiVersions": versions,
        "serverApiVersion": "1",
        "acceptedCommandSchemas": ingress,
        "producedResponseSchemas": responses,
        "eventSchemas": [],
        "catalogs": [],
        "selectionMode": "explicit",
        "features": {"charge":false,"refund":false,"find":false,"receipt":receipt,"document":false,"execution":false},
        "effects": {"sale":false,"authorize":false,"capture":false,"voidAuthorization":false,"cancel":false},
        "limits": {"maxBodyBytes":65536,"maxDepth":32},
        "lookupCompletenessPolicyRef": "BC-ENV-16",
    });
    let digest = scan_json_strict(body.to_string().as_bytes())
        .and_then(|document| document.envelope_digest("digest"))
        .map_err(|_| ProblemCode::LookupUnavailable)?;
    body["digest"] = json!(digest);
    JsonObject::encode(&body)
}
