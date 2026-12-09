use billium_core::PrefixedUlid;

/// Read an issued document by its native identity via the semantic query port.
pub struct ReadLegalDocument(pub PrefixedUlid);

/// Read the number journal in allocation order via the semantic query port.
pub struct ReadNumberJournal {
    /// Numbering series.
    pub series_ref: PrefixedUlid,
    /// Series period whose journal is requested.
    pub period_key: String,
}

mod render;
pub use render::*;
