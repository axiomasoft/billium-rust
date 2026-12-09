mod query;

use billium_core::scan_json_strict;

use crate::domain::AstFacts;
use crate::ports::{FactRepository, Result};

pub(crate) enum Command<'a> {
    Build,
    VerifyFreshness,
    Locate(&'a str),
    Slice(&'a str),
}

pub(crate) fn run(repo: &impl FactRepository, command: Command<'_>) -> Result<String> {
    match command {
        Command::Build => {
            let facts = repo.index_sources()?;
            repo.publish(&facts)?;
            Ok(format!(
                "Indexed {} crates (sourceTreeSha256={})",
                facts.crates.len(),
                facts.source_tree_sha256
            ))
        }
        Command::VerifyFreshness => {
            let facts = repo.index_sources()?;
            if repo.read()? != serde_json_canonicalizer::to_vec(&facts)? {
                return Err("stale ast-facts.json; run billium-ctx build".into());
            }
            Ok(format!(
                "FRESH (sourceTreeSha256={})",
                facts.source_tree_sha256
            ))
        }
        Command::Locate(term) => query::locate(&load(repo)?, term),
        Command::Slice(term) => query::slice(&load(repo)?, term),
    }
}

fn load(repo: &impl FactRepository) -> Result<AstFacts> {
    let facts: AstFacts = scan_json_strict(&repo.read()?)?.decode()?;
    if facts.schema_version != 1 {
        return Err("unsupported ast-facts.json schema version".into());
    }
    Ok(facts)
}
