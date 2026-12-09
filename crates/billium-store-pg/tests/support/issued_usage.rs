use super::{financial::Ledger, ledger};
use billium_core::PrefixedUlid;
use std::error::Error;

pub(super) async fn issue(
    finance: &Ledger,
    n: u64,
    invoice: &str,
    obligation_ref: &PrefixedUlid,
) -> Result<(), Box<dyn Error>> {
    let account = "original-account";
    let draft = billium_ledger::CreateInvoice {
        billing_account_ref: account.into(),
        invoice_ref: invoice.into(),
        customer_ref: "original-customer".into(),
        snapshot: None,
        lines: vec![billium_ledger::InvoiceLineInput {
            obligation_ref: obligation_ref.to_string(),
            tax_minor: 0,
            snapshot: None,
        }],
    };
    ledger::accepted(
        &finance
            .dispatch(n, &format!("draft-{invoice}"), &draft)
            .await?,
    )?;
    ledger::accepted(
        &finance
            .dispatch(
                n + 1,
                &format!("issue-{invoice}"),
                &billium_ledger::IssueInvoice {
                    billing_account_ref: account.into(),
                    invoice_ref: invoice.into(),
                    expected_revision: Some(1),
                },
            )
            .await?,
    )?;
    Ok(())
}
