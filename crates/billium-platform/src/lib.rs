//! Durable receipts and participants in the financial command runner.
#![forbid(unsafe_code)]

mod adapters;
mod application;
mod domain;
mod ports;

pub use application::run_admitted;
pub use domain::{
    AppliedCommand, BusinessRefusal, CommandReceipt, CustodyDisposition, CustodyResult, Delivery,
    DeliveryCommand, DeliveryLane, DeliveryResult, FinancialCommand, InboxCommand, InboxEffect,
    JsonObject, Observation, ObservationGrant, ObservationOrigin, OutboxCommand, OutboxEvent,
    ReceiptResult, valid_reference,
};
pub use ports::{
    CustodyHandler, EventPublisher, FinancialOperation, FinancialTransaction, OpaqueReceipt,
};
