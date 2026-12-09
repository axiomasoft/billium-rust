//! Shared deterministic scenario inputs and an isolated PostgreSQL 19 test fixture.
#![forbid(unsafe_code)]

#[path = "adapters/pg19.rs"]
mod pg19;
#[path = "domain/scenario.rs"]
mod scenario;

pub use pg19::{TestPg19, TestPostgres};
pub use scenario::Scenario;
