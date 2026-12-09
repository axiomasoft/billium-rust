use std::{future::Future, time::Duration};

/// Apply the FAST_CORE budget to the production command. Fixture setup, crash
/// recovery and the other independent PASS-2 scenarios run outside this window.
pub(super) async fn smoke<F: Future>(command: F) -> Result<F::Output, tokio::time::error::Elapsed> {
    tokio::time::timeout(Duration::from_secs(5), command).await
}
