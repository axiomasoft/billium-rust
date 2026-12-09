//! Receivables, invoice lines and account-scoped ledger queries.
#![forbid(unsafe_code)]

mod adapters;
mod application;
mod domain;
mod ports;

pub use adapters::prepare_command;
pub use application::{CreateInvoice, IssueInvoice, RecordObligation};
pub use domain::{DuePolicy, InvoiceLineInput, InvoiceTotals};
pub use ports::*;
