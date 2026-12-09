//! Rust participant in the Billium conformance JSON Lines protocol.
#![forbid(unsafe_code)]

#[path = "application/money.rs"]
mod money;
#[path = "application/parity.rs"]
mod parity;
#[path = "adapters/protocol.rs"]
mod protocol;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ops = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => money::OPS,
        [arg] if arg == "--release-parity" => parity::OPS,
        _ => return Err("usage: billium-conformance [--release-parity]".into()),
    };
    protocol::serve(std::io::stdin().lock(), std::io::stdout().lock(), ops)
}
