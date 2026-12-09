use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

use billium_core::ProblemCode;
use serde::Deserialize;

use super::module_lifecycle::{BlockerCode, OperationClass};

const SOURCE: &str = include_str!("../../../../contracts/reference/billium/specs/modules.json");

/// Built-in module and composition declarations from the pinned Billium catalog.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleManifest {
    core_api_version: semver::Version,
    ports: Vec<Port>,
    compositions: Vec<Composition>,
    modules: Vec<Descriptor>,
}

#[derive(Deserialize)]
struct Port {
    id: String,
}

#[derive(Clone, Copy, Deserialize)]
enum Requirement {
    M,
    O,
    X,
}

#[derive(Deserialize)]
struct Composition {
    id: String,
    modules: BTreeMap<String, Requirement>,
    server: Requirement,
    ports: BTreeMap<String, Requirement>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Descriptor {
    module_id: String,
    module_api_version: semver::Version,
    core_api_range: ApiRange,
    requires_modules: Vec<Dependency>,
    requires_ports: Vec<String>,
    supported_schema_read_range: SchemaRange,
    supported_schema_write_range: SchemaRange,
    migration_identities: Vec<Migration>,
    pub(super) disable_policy: DisablePolicy,
    pub(super) retirement_policy: RetirementPolicy,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiRange {
    min: semver::Version,
    max_exclusive: semver::Version,
}

impl ApiRange {
    fn contains(&self, version: &semver::Version) -> bool {
        (&self.min..&self.max_exclusive).contains(&version)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dependency {
    module_id: String,
    api_range: ApiRange,
}

#[derive(Deserialize)]
struct SchemaRange {
    min: u32,
    max: u32,
}

impl SchemaRange {
    fn contains(&self, version: u32) -> bool {
        (self.min..=self.max).contains(&version)
    }
}

#[derive(Deserialize)]
struct Migration {
    id: String,
    version: u32,
    checksum: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DisablePolicy {
    pub(super) dependents: String,
    pub(super) keeps: Vec<OperationClass>,
    pub(super) host_observation_guard: bool,
}

#[derive(Deserialize)]
pub(super) struct RetirementPolicy {
    pub(super) blockers: Vec<BlockerCode>,
}

/// The desired profile and the capabilities actually bound by its host.
pub struct InstallationConfig<'a> {
    /// Packaged composition identifier.
    pub composition: &'a str,
    /// Desired modules. Duplicates are configuration errors.
    pub modules: &'a [&'a str],
    /// Whether the server is present.
    pub server: bool,
    /// Bound host or module ports.
    pub ports: &'a [&'a str],
}

/// A checkpoint in a packaged module's source schema stream. The Rust PG store
/// tracks its separate, checksummed SQLx migration stream.
pub struct SchemaCheckpoint {
    /// Applied source schema version.
    pub version: u32,
    /// Source migration ID to checksummed identity.
    pub applied: BTreeMap<String, String>,
}

/// Diagnostic with the stable donor finding code and affected subject.
#[derive(Debug, PartialEq, Eq)]
pub struct ModuleFinding {
    /// Finding code from the packaged catalog.
    pub code: &'static str,
    /// Module, composition, server or port affected by the finding.
    pub subject: String,
}

fn finding(code: &'static str, subject: &str) -> ModuleFinding {
    ModuleFinding {
        code,
        subject: subject.into(),
    }
}

impl ModuleManifest {
    /// Load the immutable catalog packaged with the Rust build.
    pub fn packaged() -> Result<&'static Self, ProblemCode> {
        static MANIFEST: OnceLock<Result<ModuleManifest, ProblemCode>> = OnceLock::new();
        MANIFEST
            .get_or_init(|| {
                serde_json::from_str(SOURCE).map_err(|_| ProblemCode::SchemaUnsupported)
            })
            .as_ref()
            .map_err(|code| *code)
    }

    pub(super) fn descriptor(&self, module: &str) -> Option<&Descriptor> {
        self.modules.iter().find(|desc| desc.module_id == module)
    }

    /// Published API version for a module in the packaged catalog.
    pub(crate) fn api_version(&self, module: &str) -> Option<&semver::Version> {
        self.descriptor(module).map(|desc| &desc.module_api_version)
    }

    /// Whether this module has the named direct or transitive prerequisite.
    pub fn depends_on(&self, module: &str, dependency: &str) -> bool {
        let mut visited = BTreeSet::new();
        let mut pending = vec![module];
        while let Some(next) = pending.pop() {
            if visited.insert(next)
                && let Some(desc) = self.descriptor(next)
            {
                for required in &desc.requires_modules {
                    if required.module_id == dependency {
                        return true;
                    }
                    pending.push(&required.module_id);
                }
            }
        }
        false
    }

    /// Direct prerequisites that must be accepting before a module can resume.
    pub fn prerequisites(&self, module: &str) -> impl Iterator<Item = &str> {
        self.descriptor(module).into_iter().flat_map(|desc| {
            desc.requires_modules
                .iter()
                .map(|dependency| dependency.module_id.as_str())
        })
    }

    /// Validate M/O/X, dependency/API compatibility, and bound ports.
    pub fn check(&self, cfg: &InstallationConfig<'_>) -> Result<Vec<String>, Vec<ModuleFinding>> {
        let Some(profile) = self
            .compositions
            .iter()
            .find(|row| row.id == cfg.composition)
        else {
            return Err(vec![finding("module.composition_unknown", cfg.composition)]);
        };
        let mut findings = Vec::new();
        let mut selected = BTreeSet::new();
        for &module in cfg.modules {
            if !selected.insert(module) {
                findings.push(finding("module.duplicate_id", module));
            }
            if self.descriptor(module).is_none() {
                findings.push(finding("module.unknown", module));
            }
        }
        let mut enforce =
            |id: &str, rule: Requirement, enabled: bool, forbidden, required| match (rule, enabled)
            {
                (Requirement::M, false) => findings.push(finding(required, id)),
                (Requirement::X, true) => findings.push(finding(forbidden, id)),
                _ => {}
            };
        for (module, rule) in &profile.modules {
            enforce(
                module,
                *rule,
                selected.contains(module.as_str()),
                "module.composition_forbidden",
                "module.composition_required",
            );
        }
        enforce(
            "server",
            profile.server,
            cfg.server,
            "module.composition_forbidden",
            "module.composition_required",
        );
        for (port, rule) in &profile.ports {
            enforce(
                port,
                *rule,
                cfg.ports.contains(&port.as_str()),
                "module.port_forbidden",
                "module.port_missing",
            );
        }
        for &port in cfg.ports {
            if !self.ports.iter().any(|known| known.id == port) {
                findings.push(finding("module.port_unknown", port));
            }
        }
        let mut pending = Vec::new();
        for desc in self
            .modules
            .iter()
            .filter(|desc| selected.contains(desc.module_id.as_str()))
        {
            let id = desc.module_id.as_str();
            pending.push(desc);
            if !desc.core_api_range.contains(&self.core_api_version) {
                findings.push(finding("module.core_api_unsupported", id));
            }
            for dep in &desc.requires_modules {
                if let Some(required) = self
                    .descriptor(&dep.module_id)
                    .filter(|_| selected.contains(dep.module_id.as_str()))
                {
                    if !dep.api_range.contains(&required.module_api_version) {
                        findings.push(finding("module.dependency_range", id));
                    }
                } else {
                    findings.push(finding("module.dependency_missing", id));
                }
            }
            for port in &desc.requires_ports {
                if !cfg.ports.contains(&port.as_str()) {
                    findings.push(finding("module.port_missing", id));
                }
            }
        }
        if !findings.is_empty() {
            return Err(findings);
        }
        let mut order = Vec::new();
        while !pending.is_empty() {
            let next = pending.iter().position(|desc| {
                desc.requires_modules
                    .iter()
                    .all(|dep| order.contains(&dep.module_id))
            });
            let Some(next) = next else {
                return Err(vec![finding("module.dependency_cycle", cfg.composition)]);
            };
            order.push(pending.remove(next).module_id.clone());
        }
        Ok(order)
    }

    /// Check read and write support independently against the source checkpoint.
    /// History requires read support even when new work is disabled.
    pub fn check_schema(
        &self,
        module: &str,
        installed: &SchemaCheckpoint,
        writes: bool,
    ) -> Vec<ModuleFinding> {
        let Some(desc) = self.descriptor(module) else {
            return vec![finding("module.unknown", module)];
        };
        let version = installed.version;
        let mut findings = Vec::new();
        if !desc.supported_schema_read_range.contains(version) {
            findings.push(finding("module.schema_read_unsupported", module));
        }
        if writes && !desc.supported_schema_write_range.contains(version) {
            findings.push(finding("module.schema_write_unsupported", module));
        }
        let required = if writes {
            desc.supported_schema_write_range.min.max(version)
        } else {
            version
        };
        if version == 0
            || desc.migration_identities.iter().any(|migration| {
                migration.version <= required
                    && installed.applied.get(&migration.id) != Some(&migration.checksum)
            })
        {
            findings.push(finding("module.migration_unapplied", module));
        }
        findings
    }
}
