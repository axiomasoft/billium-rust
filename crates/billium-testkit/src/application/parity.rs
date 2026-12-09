use billium_core::{ProblemCode, scan_json_strict};
use billium_platform::{InstallationConfig, ModuleManifest};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub(crate) const OPS: &[&str] = &[
    "money.parse",
    "money.format",
    "canon.canonicalize",
    "canon.digest",
    "module.check",
];

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum Evidence {
    Canonical { text: String },
    Digest { digest: String },
    Composition { order: Vec<String> },
    Findings { findings: Vec<Finding> },
}

#[derive(Serialize)]
pub(crate) struct Finding {
    code: &'static str,
    subject: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Composition<'a> {
    profile: &'a str,
    modules: Vec<&'a str>,
    ports: Vec<&'a str>,
    server: bool,
}

pub(crate) fn run(op: &str, args: Map<String, Value>) -> Result<Evidence, ProblemCode> {
    let invalid = |_| ProblemCode::ValidationInvalid;
    if op == "module.check" {
        let args = Value::Object(args);
        let config = Composition::deserialize(&args).map_err(invalid)?;
        return Ok(ModuleManifest::packaged()?
            .check(&InstallationConfig {
                composition: config.profile,
                modules: &config.modules,
                ports: &config.ports,
                server: config.server,
            })
            .map_or_else(
                |errors| Evidence::Findings {
                    findings: errors
                        .into_iter()
                        .map(|error| Finding {
                            code: error.code,
                            subject: error.subject,
                        })
                        .collect(),
                },
                |order| Evidence::Composition { order },
            ));
    }

    let raw = args
        .get("json_text")
        .and_then(Value::as_str)
        .ok_or(ProblemCode::ValidationInvalid)?;
    let checked = scan_json_strict(raw.as_bytes()).map_err(|_| ProblemCode::ValidationInvalid)?;
    match op {
        "canon.canonicalize" => {
            let bytes = checked
                .canonical_bytes()
                .map_err(|_| ProblemCode::ValidationInvalid)?;
            let text = String::from_utf8(bytes).map_err(|_| ProblemCode::ValidationInvalid)?;
            Ok(Evidence::Canonical { text })
        }
        "canon.digest" => checked
            .envelope_digest("digest")
            .map(|digest| Evidence::Digest { digest })
            .map_err(|_| ProblemCode::ValidationInvalid),
        _ => Err(ProblemCode::ValidationInvalid),
    }
}
