//! Recovery-only import of signed historical snapshots and retained tails.
#![forbid(unsafe_code)]
mod adapters;
mod application;
mod domain;
mod ports;

pub use adapters::{seal_archive, verify_archive};
pub use application::{HistoryPreview, PreparedRow};
pub use domain::{
    ArchiveScope, HistoryExport, HistoryKey, HistoryRow, SanitizationPolicy, TailEntry,
};
pub use ports::{ApplyHistory, ArchivedRow, PreviewHistory, SignedArchive};
