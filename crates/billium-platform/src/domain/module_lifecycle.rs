use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{ModuleManifest, module_manifest::Descriptor};

/// Lifecycle of an installed module. Each transition advances one generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleState {
    /// Admit new and previously reserved work.
    Accepting,
    /// Finish previously reserved work and retain recovery.
    Draining,
    /// Recover outcomes and record observed facts.
    RecoveryOnly,
    /// Retain receipts and history.
    Retired,
}

impl ModuleState {
    /// Stable persisted state identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accepting => "accepting",
            Self::Draining => "draining",
            Self::RecoveryOnly => "recovery_only",
            Self::Retired => "retired",
        }
    }

    /// Decode the state from the installation journal.
    pub fn from_stored(value: &str) -> Option<Self> {
        Some(match value {
            "accepting" => Self::Accepting,
            "draining" => Self::Draining,
            "recovery_only" => Self::RecoveryOnly,
            "retired" => Self::Retired,
            _ => return None,
        })
    }

    fn can_transition_to(self, target: Self) -> bool {
        matches!(
            (self, target),
            (Self::Accepting, Self::Draining)
                | (Self::Draining, Self::Accepting | Self::RecoveryOnly)
                | (Self::RecoveryOnly, Self::Retired)
        )
    }
}

/// Admission is based on the effect of an operation and its prior binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationClass {
    /// New business intent.
    NewIntent,
    /// Completion under a previously frozen binding.
    FrozenIntentCompletion,
    /// Refund with the original owner, current rights and capacity.
    OriginalOwnerRefund,
    /// Replay from a persisted receipt.
    ReceiptReplay,
    /// Historical read.
    HistoricalRead,
    /// Resolve an unknown effect with the original owner.
    UnknownResolution,
    /// Accept custody of a valid callback.
    CallbackCustody,
    /// Record a confirmed external observation.
    ObservedFactRecording,
}

impl OperationClass {
    const ALL: [Self; 8] = [
        Self::NewIntent,
        Self::FrozenIntentCompletion,
        Self::OriginalOwnerRefund,
        Self::ReceiptReplay,
        Self::HistoricalRead,
        Self::UnknownResolution,
        Self::CallbackCustody,
        Self::ObservedFactRecording,
    ];

    fn served(self, state: ModuleState, descriptor: &Descriptor) -> bool {
        use ModuleState::*;
        use OperationClass::*;
        let historical = matches!(self, ReceiptReplay | HistoricalRead);
        if state == Accepting {
            return true;
        }
        descriptor.disable_policy.keeps.contains(&self)
            && match state {
                Accepting => true,
                Draining => self != NewIntent,
                RecoveryOnly => {
                    historical
                        || matches!(
                            self,
                            UnknownResolution | CallbackCustody | ObservedFactRecording
                        )
                }
                Retired => historical,
            }
    }
}

/// Stable donor blocker identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerCode {
    /// The module is absent from the packaged catalog.
    ModuleUnknown,
    /// The target is not a valid lifecycle step.
    TransitionInvalid,
    /// Accepted operations still need completion.
    PendingOperations,
    /// Unknown provider effects still need resolution.
    UnknownEffects,
    /// Consumers have unfilled feed gaps.
    FeedGaps,
    /// Facts still need export.
    UnexportedFacts,
    /// Durable deliveries still need processing.
    OutboxInboxGaps,
    /// Historical records lack a compatible reader.
    HistoricalReaderMissing,
    /// Dependent modules still require this module.
    DependentModuleActive,
    /// Resume requires every prerequisite to be accepting.
    DependencyNotAccepting,
    /// Host still accepts observations for ledger.
    HostObservationsActive,
    /// Original execution bindings still require service.
    ActiveBindings,
    /// Recovery depends on available credentials.
    SecretRecoveryDependency,
    /// Outstanding retention floor.
    RetentionFloor,
    /// History is present and the module is not retired.
    ModuleNotRetired,
    /// History requires a compatible recovery bundle.
    ReadBundleMissing,
}

/// Facts checked by the owning module at the current generation.
#[derive(Debug, Default)]
pub struct TransitionFacts {
    /// Owner-reported counts indexed by blocker code.
    pub counts: BTreeMap<BlockerCode, u32>,
    /// Host is still accepting payment observations.
    pub host_accepts_observations: bool,
    /// The installation has used this module.
    pub has_history: bool,
    /// A compatible historical reader is installed independently of the binary.
    pub read_bundle_installed: bool,
}

/// Read-only transition or uninstall verdict. Previews never imply a data purge.
#[derive(Debug, PartialEq, Eq)]
pub struct ModulePreview {
    /// Blocking conditions and their counts.
    pub blockers: BTreeMap<BlockerCode, u32>,
    /// Accepting dependents that would have to move with the module.
    pub cascade: Vec<String>,
    /// Operation classes the proposed state keeps serving.
    pub still_served: Vec<OperationClass>,
}

impl ModuleManifest {
    /// Decide whether a class remains available at the locked module state.
    pub fn admits(&self, module: &str, state: ModuleState, class: OperationClass) -> bool {
        self.descriptor(module)
            .is_some_and(|desc| class.served(state, desc))
    }

    /// Preview the target state. A missing target previews binary uninstall.
    pub fn preview(
        &self,
        module: &str,
        current: ModuleState,
        target: Option<ModuleState>,
        facts: &TransitionFacts,
        dependents: Vec<String>,
    ) -> ModulePreview {
        use BlockerCode::*;
        use ModuleState::*;
        let mut preview = ModulePreview {
            blockers: BTreeMap::new(),
            cascade: Vec::new(),
            still_served: Vec::new(),
        };
        let Some(desc) = self.descriptor(module) else {
            preview.blockers.insert(ModuleUnknown, 1);
            return preview;
        };
        let after = target.unwrap_or(current);
        preview.still_served = OperationClass::ALL
            .into_iter()
            .filter(|class| class.served(after, desc))
            .collect();
        if target.is_some_and(|state| !current.can_transition_to(state)) {
            preview.blockers.insert(TransitionInvalid, 1);
            return preview;
        }
        if target.is_none() && facts.has_history {
            if current != Retired {
                preview.blockers.insert(ModuleNotRetired, 1);
            }
            if !facts.read_bundle_installed {
                preview.blockers.insert(ReadBundleMissing, 1);
            }
        }

        let retiring = matches!(target, None | Some(Retired));
        if target == Some(Accepting) {
            return preview;
        }
        if !dependents.is_empty() {
            if !retiring && desc.disable_policy.dependents == "cascade" {
                preview.cascade = dependents;
            } else {
                preview.blockers.insert(
                    DependentModuleActive,
                    u32::try_from(dependents.len()).unwrap_or(u32::MAX),
                );
            }
        }
        if target.is_some()
            && desc.disable_policy.host_observation_guard
            && facts.host_accepts_observations
        {
            preview.blockers.insert(HostObservationsActive, 1);
        }
        for (&code, &count) in &facts.counts {
            if count > 0
                && (code == HistoricalReaderMissing
                    || (target == Some(RecoveryOnly) && code == PendingOperations)
                    || (retiring && desc.retirement_policy.blockers.contains(&code)))
            {
                preview.blockers.insert(code, count);
            }
        }
        preview
    }
}
