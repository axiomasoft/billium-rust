//! Rust participant in the Billium conformance JSON Lines protocol.
#![forbid(unsafe_code)]

#[path = "application/money.rs"]
mod money;
#[path = "adapters/protocol.rs"]
mod protocol;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    protocol::serve(std::io::stdin().lock(), std::io::stdout().lock())
}
