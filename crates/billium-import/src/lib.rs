//! Recovery-only import of signed historical snapshots and retained tails.
#![forbid(unsafe_code)]
mod adapters;
mod application;
mod domain;
mod ports;

pub use adapters::{seal_archive, verify_archive};
pub use application::{HistoryPreview, PreparedRow, barrier_report};
pub use domain::{
    ArchiveScope, HistoryExport, HistoryKey, HistoryRow, SanitizationPolicy, TailEntry,
};
pub use ports::{
    ApplyHistory, ArchivedRow, PreviewHistory, ReconcileHistory, ResumeHistory, SignedArchive,
};

pub use adapters::{VerifiedActivation, VerifiedCutover, verify_cutover};
pub use domain::cutover::{CutoverScope, WriterSession};
