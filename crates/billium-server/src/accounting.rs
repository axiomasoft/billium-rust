use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportConfig {
    pub subscriber: String,
    pub kid: String,
    pub public_key: String,
    pub wakeup_url: Option<String>,
    pub wakeup_ca_pem: Option<PathBuf>,
}
