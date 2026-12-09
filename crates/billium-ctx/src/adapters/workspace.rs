use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use super::{cargo, symbols};
use crate::domain::{AstFacts, CrateFacts};
use crate::ports::Result;

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    path: Option<PathBuf>,
    kind: Option<String>,
}

#[derive(Default)]
struct SourceTree(BTreeMap<String, [u8; 32]>);

impl SourceTree {
    fn read(&mut self, root: &Path, path: &Path) -> Result<(String, String)> {
        let relative = path
            .strip_prefix(root)?
            .to_str()
            .ok_or("non-UTF-8 workspace path")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        let text = fs::read_to_string(path).map_err(|e| format!("{relative}: {e}"))?;
        self.0
            .insert(relative.clone(), Sha256::digest(text.as_bytes()).into());
        Ok((relative, text))
    }

    // AiFina's sourceTreeSha256 framing includes the path even for identical file contents.
    fn revision(self) -> String {
        let mut tree = Sha256::new();
        for (path, hash) in self.0 {
            tree.update(path.as_bytes());
            tree.update(b"\0");
            tree.update(hash);
            tree.update(b"\n");
        }
        format!("{:x}", tree.finalize())
    }
}

pub(super) fn index(root: &Path) -> Result<AstFacts> {
    let raw = cargo(&[
        "metadata",
        "--offline",
        "--no-deps",
        "--format-version",
        "1",
    ])?;
    let members = serde_json::from_slice::<Metadata>(&raw)?.packages;
    let mut tree = SourceTree::default();
    tree.read(root, &root.join("Cargo.toml"))?;
    let mut directories = BTreeMap::new();
    for package in &members {
        let dir = package
            .manifest_path
            .parent()
            .ok_or("invalid package manifest path")?;
        directories.insert(dir, &package.name);
    }

    let mut crates = Vec::new();
    let mut reverse = BTreeMap::<String, BTreeSet<String>>::new();
    for package in &members {
        let (manifest, _) = tree.read(root, &package.manifest_path)?;
        let relative_path = Path::new(&manifest)
            .parent()
            .and_then(Path::to_str)
            .ok_or("invalid package directory")?;
        let mut public_symbols = Vec::new();
        for entry in WalkDir::new(root.join(relative_path).join("src")) {
            let entry = entry?;
            if entry.file_type().is_file()
                && entry.path().extension().is_some_and(|ext| ext == "rs")
            {
                let (file, source) = tree.read(root, entry.path())?;
                symbols::collect(&file, &source, &mut public_symbols)?;
            }
        }
        public_symbols.sort();
        let dependencies: BTreeSet<_> = package
            .dependencies
            .iter()
            .filter(|dep| dep.kind.is_none())
            .filter_map(|dep| directories.get(dep.path.as_deref()?).copied().cloned())
            .collect();
        for dependency in &dependencies {
            reverse
                .entry(dependency.clone())
                .or_default()
                .insert(package.name.clone());
        }
        crates.push(CrateFacts {
            name: package.name.clone(),
            relative_path: relative_path.into(),
            dependencies: dependencies.into_iter().collect(),
            dependents: Vec::new(),
            public_symbols,
        });
    }
    crates.sort_by(|a, b| a.name.cmp(&b.name));
    for krate in &mut crates {
        krate.dependents = reverse
            .remove(&krate.name)
            .unwrap_or_default()
            .into_iter()
            .collect();
    }
    Ok(AstFacts {
        schema_version: 1,
        source_tree_sha256: tree.revision(),
        crates,
    })
}
