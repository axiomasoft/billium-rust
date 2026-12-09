//! Saved-method consent and collection payment authority.
#![forbid(unsafe_code)]

mod application;
mod domain;
mod ports;

pub use application::*;
pub use domain::*;
pub use ports::*;
