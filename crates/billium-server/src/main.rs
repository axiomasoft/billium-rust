//! Command-line entry point for the Billium HTTP runtime.
#![forbid(unsafe_code)]

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    billium_server::run().await
}
