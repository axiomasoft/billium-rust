use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AstFacts {
    pub schema_version: u32,
    pub source_tree_sha256: String,
    pub crates: Vec<CrateFacts>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CrateFacts {
    pub name: String,
    pub relative_path: String,
    pub dependencies: Vec<String>,
    pub dependents: Vec<String>,
    pub public_symbols: Vec<SymbolFact>,
}

#[derive(Serialize, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct SymbolFact {
    pub kind: String,
    pub name: String,
    pub signature: String,
    pub file: String,
    pub line: usize,
}
