use billium_ledger::{
    AdjustObligation, Allocate, CreateInvoice, DeclareSettlementIntent, IssueCreditNote,
    IssueInvoice, MarkUncollectible, RecordCustomerCredit, RecordObligation, RecordWriteOff,
    ReverseAllocation, prepare_command,
};
use billium_ports::CommandBus;
use billium_store_pg::{PgFinancialRunner, ReceivableHandler};
use serde::Deserialize;

use super::{CommandRequest, LedgerHost, Outcome, decode, identity, receipt};

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
enum Command {
    RecordObligation(RecordObligation),
    AdjustObligation(AdjustObligation),
    CreateInvoice(CreateInvoice),
    IssueInvoice(IssueInvoice),
    IssueCreditNote(IssueCreditNote),
    DeclareSettlementIntent(DeclareSettlementIntent),
    Allocate(Allocate),
    ReverseAllocation(ReverseAllocation),
    MarkUncollectible(MarkUncollectible),
    RecordCustomerCredit(RecordCustomerCredit),
    RecordWriteOff(RecordWriteOff),
}

pub(super) async fn command(host: &LedgerHost, body: serde_json::Value) -> Outcome {
    let CommandRequest {
        command_key,
        command,
    } = decode(body)?;
    let (id, at) = identity()?;
    macro_rules! dispatch {
        ($input:expr, $kind:ty) => {
            PgFinancialRunner::new(host.store.clone(), ReceivableHandler::<$kind>::new(at))
                .dispatch(
                    &host.context.financial,
                    &command_key,
                    prepare_command(id, &$input)?,
                )
                .await?
        };
    }
    let outcome = match command {
        Command::RecordObligation(input) => dispatch!(input, RecordObligation),
        Command::AdjustObligation(input) => dispatch!(input, AdjustObligation),
        Command::CreateInvoice(input) => dispatch!(input, CreateInvoice),
        Command::IssueInvoice(input) => dispatch!(input, IssueInvoice),
        Command::IssueCreditNote(input) => dispatch!(input, IssueCreditNote),
        Command::DeclareSettlementIntent(input) => dispatch!(input, DeclareSettlementIntent),
        Command::Allocate(input) => dispatch!(input, Allocate),
        Command::ReverseAllocation(input) => dispatch!(input, ReverseAllocation),
        Command::MarkUncollectible(input) => dispatch!(input, MarkUncollectible),
        Command::RecordCustomerCredit(input) => dispatch!(input, RecordCustomerCredit),
        Command::RecordWriteOff(input) => dispatch!(input, RecordWriteOff),
    };
    receipt(host, outcome)
}
