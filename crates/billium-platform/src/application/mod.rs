mod feed;

use crate::{
    BusinessRefusal, FinancialCommand, FinancialOperation, FinancialTransaction, ReceiptResult,
    valid_reference,
};
use billium_core::{ProblemCode, ReceiptPolicy};
pub use feed::plan_feed_sources;

/// Run a newly admitted claim. The caller commits the returned result, or rolls
/// back the entire root on error. Committing also releases the body savepoint.
pub async fn run_admitted<T: FinancialTransaction>(
    tx: &mut T,
    handler: &impl FinancialOperation<T>,
    command: &FinancialCommand,
) -> Result<ReceiptResult, BusinessRefusal> {
    tx.begin_body().await?;
    match handler.apply(tx, command).await {
        Ok(applied) => {
            if !valid_reference(&applied.class) {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            for event in &applied.events {
                tx.append_event(command.id(), event).await?;
            }
            handler.project(tx, command, &applied).await?;
            Ok(ReceiptResult::Accepted {
                class: applied.class,
                body: applied.body,
            })
        }
        Err(refusal) if refusal.problem.policy().receipt == ReceiptPolicy::Stored => {
            tx.discard_body().await?;
            Ok(ReceiptResult::Refused(refusal))
        }
        Err(refusal) => Err(refusal),
    }
}
