use std::error::Error;

use billium_core::Money;
use billium_ledger::{
    Allocate, AllocationSource, RecordCustomerCredit, RecordObligation, ReverseAllocation,
};

use super::{accepted, ledger::Ledger};

/// The refunded placement reopens the ledger balance. Collection must exclude the
/// released amount when calculating the next debit.
async fn refund_placement(ledger: &Ledger, debt: &str, money: Money) -> Result<(), Box<dyn Error>> {
    let account = "billing-a";
    accepted(
        &ledger
            .dispatch(
                210,
                "prepayment",
                &RecordCustomerCredit {
                    billing_account_ref: account.into(),
                    credit_ref: "prepaid".into(),
                    source_ref: "host-credit".into(),
                    money,
                },
            )
            .await?,
    )?;
    accepted(
        &ledger
            .dispatch(
                211,
                "placement",
                &Allocate {
                    billing_account_ref: account.into(),
                    allocation_ref: "placed".into(),
                    obligation_ref: debt.into(),
                    money,
                    source: AllocationSource::CustomerCredit {
                        credit_ref: "prepaid".into(),
                    },
                    cause: "manual".into(),
                },
            )
            .await?,
    )?;
    accepted(
        &ledger
            .dispatch(
                212,
                "refund-reversal",
                &ReverseAllocation {
                    billing_account_ref: account.into(),
                    reversal_ref: "released".into(),
                    original_entry_ref: "allocation:placed".into(),
                    remainder: None,
                    cause: "refund".into(),
                },
            )
            .await?,
    )?;
    Ok(())
}

pub(super) async fn obligations(
    ledger: &Ledger,
    n: u64,
    money: Money,
) -> Result<(String, RecordObligation), Box<dyn Error>> {
    let debt = RecordObligation {
        billing_account_ref: "billing-a".into(),
        obligation_ref: format!("debt-{n}"),
        basis_ref: format!("basis-{n}"),
        customer_ref: "customer-a".into(),
        component_ref: "component-a".into(),
        money: if n == 10 {
            Money::new(1000, money.currency)
        } else {
            money
        },
        terms_digest: super::evidence(),
        price_version_ref: None,
        tax_snapshot_ref: None,
        due_policy: None,
    };
    accepted(&ledger.dispatch(n, &debt.obligation_ref, &debt).await?)?;
    if n == 10 {
        refund_placement(
            ledger,
            &debt.obligation_ref,
            Money::new(300, money.currency),
        )
        .await?;
    }
    let other = RecordObligation {
        obligation_ref: format!("other-{n}"),
        basis_ref: format!("other-basis-{n}"),
        ..debt
    };
    accepted(
        &ledger
            .dispatch(220 + n, &other.obligation_ref, &other)
            .await?,
    )?;
    Ok((debt.obligation_ref, other))
}
