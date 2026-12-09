//! Receivables, invoice lines and account-scoped ledger queries.
#![forbid(unsafe_code)]

mod adapters;
mod application;
mod domain;
mod ports;

pub use adapters::prepare_command;
pub use application::*;
pub use domain::{
    DuePolicy, InvoiceLineInput, InvoiceTotals, PaymentDecision, PaymentObservation,
    PaymentRevision, PaymentStatus, RefundAuthorization, adjusted_balance, valid_digest,
};
pub use ports::*;
