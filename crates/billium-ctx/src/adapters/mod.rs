mod symbols;
mod workspace;

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

use crate::domain::AstFacts;
use crate::ports::{FactRepository, Result};

const ARTIFACT: &str = "architecture/generated/ast-facts.json";

pub(crate) struct CargoWorkspace {
    root: PathBuf,
}

fn cargo(args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    Ok(output.stdout)
}

impl CargoWorkspace {
    pub(crate) fn discover() -> Result<Self> {
        let path = cargo(&["locate-project", "--workspace"])?;
        #[derive(serde::Deserialize)]
        struct Project {
            root: PathBuf,
        }
        let manifest = serde_json::from_slice::<Project>(&path)?.root;
        let root = manifest
            .parent()
            .ok_or("missing workspace directory")?
            .into();
        Ok(Self { root })
    }
}

impl FactRepository for CargoWorkspace {
    fn index_sources(&self) -> Result<AstFacts> {
        workspace::index(&self.root)
    }

    fn publish(&self, facts: &AstFacts) -> Result<()> {
        let target = self.root.join(ARTIFACT);
        let parent = target.parent().ok_or("missing artifact directory")?;
        std::fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(&serde_json_canonicalizer::to_vec(facts)?)?;
        file.as_file().sync_all()?;
        file.persist(target)?;
        Ok(())
    }

    fn read(&self) -> Result<Vec<u8>> {
        let path = self.root.join(ARTIFACT);
        std::fs::read(path).map_err(|e| format!("{ARTIFACT}: {e}; run billium-ctx build").into())
    }
}
