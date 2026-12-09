//! Durable receipts and participants in the financial command runner.
#![forbid(unsafe_code)]

mod adapters;
mod application;
mod domain;
mod ports;

pub use application::run_admitted;
pub use domain::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, JsonObject, OutboxEvent,
    ReceiptResult, valid_reference,
};
pub use ports::{FinancialOperation, FinancialTransaction, OpaqueReceipt};
