//! Approved billing document snapshots, legal numbering and correction links.
#![forbid(unsafe_code)]

mod application;
mod domain;
mod ports;

pub use application::*;
pub use domain::*;
pub use ports::*;
