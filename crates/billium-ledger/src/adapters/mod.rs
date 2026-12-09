use billium_core::{PrefixedUlid, ProblemCode};
use billium_platform::FinancialCommand;
use serde::Serialize;

/// Prepare a typed ledger input for the financial bus. The proposed receipt ID
/// and host clock are independent of the command's semantic digest.
pub fn prepare_command(
    id: PrefixedUlid,
    input: &impl Serialize,
) -> Result<FinancialCommand, ProblemCode> {
    let bytes = serde_json::to_vec(input).map_err(|_| ProblemCode::ValidationInvalid)?;
    FinancialCommand::new(id, &bytes)
}
