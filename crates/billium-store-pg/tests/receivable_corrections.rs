//! | Pinned donor | Scenario | Verified economic result |
//! |---|---|---|
//! | Billium a3910f4, DocumentCorrectionTest::test_partial_bundle_credit_golden_lineage_and_overcredit_db_backstops | cmd-cn-1 on inv-bundle | 600 + 179 credited against 1191 + 358 EUR minor. Original gross 1549 and tax 215 survive. |
//! | Billium a3910f4, ledger routines 200002–200004 and DocumentCorrectionTest::test_paid_invoice_reverse_allocations_positive_correction_void_reissue_and_write_off | Draft adjustment, customer funds, write-off | Draft change freezes at issue. Credit retains its source. Write-off links to the original and preserves its terms. |

use std::{
    error::Error,
    time::{Duration, Instant},
};

use billium_core::{Money, ProblemCode, UtcTimestamp};
use billium_ledger::{
    AdjustObligation, CreateInvoice, CreditNoteLine, CreditNoteMode, InvoiceLineInput,
    IssueCreditNote, IssueInvoice, MarkUncollectible, ReadInvoice, ReadInvoiceCorrections,
    ReadObligation, RecordCustomerCredit, RecordObligation, RecordWriteOff, prepare_command,
};
use billium_platform::{CommandReceipt, FinancialOperation, JsonObject};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{
    FinancialContext, PgFinancialRunner, PgStore, ReceivableHandler, TenantScope, TenantTx,
};
use billium_testkit::TestPg19;
use serde::Serialize;
use serde_json::json;

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/receivables.rs"]
mod ledger_fixture;
mod support;
use ledger_fixture::{accepted, context, id};
use support::{Fixture, TENANT};

struct Ledger {
    store: PgStore,
    ctx: FinancialContext,
    at: UtcTimestamp,
}

impl Ledger {
    async fn dispatch<C: Serialize>(
        &self,
        n: u64,
        key: &str,
        input: &C,
    ) -> Result<CommandReceipt, Box<dyn Error>>
    where
        ReceivableHandler<C>: FinancialOperation<TenantTx>,
    {
        PgFinancialRunner::new(self.store.clone(), ReceivableHandler::<C>::new(self.at))
            .dispatch(&self.ctx, key, prepare_command(id(n)?, input)?)
            .await
            .map_err(|p| format!("{key}: {}", p.title).into())
    }
}

#[tokio::test]
async fn corrections_preserve_the_issued_bundle_and_its_source() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let started = Instant::now();
    let fixture = Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(TENANT, "inst", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let ledger = Ledger {
        store,
        ctx: context(&scope)?,
        at: "2026-12-01T00:00:00Z".parse()?,
    };
    let eur = "EUR".parse()?;
    let account = "account-bundle";
    let invoice = "inv-bundle";
    for (n, r, amount) in [(1, "ob-b1", 1190), (2, "ob-b2", 358)] {
        let input = RecordObligation {
            billing_account_ref: account.into(),
            obligation_ref: r.into(),
            basis_ref: format!("basis-{r}"),
            customer_ref: "cust-b".into(),
            component_ref: "component".into(),
            money: Money::new(amount, eur),
            terms_digest: format!("sha256:{}", "a".repeat(64)),
            price_version_ref: None,
            tax_snapshot_ref: None,
            due_policy: None,
        };
        accepted(&ledger.dispatch(n, r, &input).await?)?;
    }
    let create = CreateInvoice {
        billing_account_ref: account.into(),
        invoice_ref: invoice.into(),
        customer_ref: "cust-b".into(),
        snapshot: Some(JsonObject::encode(&json!({"legalName":"Bundle Buyer"}))?),
        lines: [("ob-b1", 190), ("ob-b2", 25)]
            .into_iter()
            .map(|(r, t)| InvoiceLineInput {
                obligation_ref: r.into(),
                tax_minor: t,
                snapshot: None,
            })
            .collect(),
    };
    accepted(&ledger.dispatch(3, "create-inv-bundle", &create).await?)?;
    let mut adjustment = AdjustObligation {
        billing_account_ref: account.into(),
        adjustment_ref: "adj-first".into(),
        obligation_ref: "ob-b1".into(),
        money: Money::new(1, eur),
        cause_ref: "price-update".into(),
    };
    accepted(&ledger.dispatch(4, "adjust-draft", &adjustment).await?)?;
    let issue = IssueInvoice {
        billing_account_ref: account.into(),
        invoice_ref: invoice.into(),
        expected_revision: Some(2),
    };
    let issued = ledger.dispatch(5, "issue-bundle", &issue).await?;
    accepted(&issued)?;
    let read = || ReadInvoice {
        account: account.into(),
        reference: invoice.into(),
    };
    let original = ledger
        .store
        .execute(&scope, read())
        .await
        .map_err(|p| p.title)?;
    adjustment.adjustment_ref = "adj-late".into();
    assert_eq!(
        accepted(&ledger.dispatch(6, "late-adjust", &adjustment).await?),
        Err(ProblemCode::InvoiceFrozen)
    );

    let mut note = IssueCreditNote {
        billing_account_ref: account.into(),
        credit_note_ref: "cn-1".into(),
        invoice_ref: invoice.into(),
        mode: CreditNoteMode::OpenOnly,
        lines: [("ob-b1", 600), ("ob-b2", 179)]
            .into_iter()
            .map(|(r, m)| CreditNoteLine {
                obligation_ref: r.into(),
                money: Money::new(m, eur),
            })
            .collect(),
        reason: "first_partial_credit".into(),
        legal_document_ref: None,
    };
    let result = ledger.dispatch(7, "cmd-cn-1", &note).await?;
    let lines = json!([
        {"credit_note_ref":"cn-1#1","obligation_ref":"ob-b1","amount_minor":"600","released_minor":"0","released":[]},
        {"credit_note_ref":"cn-1#2","obligation_ref":"ob-b2","amount_minor":"179","released_minor":"0","released":[]}
    ]);
    assert_eq!(
        accepted(&result)?,
        &JsonObject::encode(&json!({
            "receipt_ref":"credit-note:cn-1","credit_note_ref":"cn-1","invoice_ref":invoice,"mode":"open_only",
            "reason":"first_partial_credit","legal_document_ref":null,"currency":"EUR","lines":lines
        }))?
    );
    let replay = ledger.dispatch(8, "cmd-cn-1", &note).await?;
    assert!(replay.replayed);
    assert_eq!((result.id, result.result), (replay.id, replay.result));
    note.credit_note_ref = "cn-too-much".into();
    note.lines[0].money = Money::new(1, eur);
    note.lines[1].money = Money::new(180, eur);
    assert_eq!(
        accepted(&ledger.dispatch(9, "overcredit", &note).await?),
        Err(ProblemCode::AllocationExceedsOpen)
    );

    let credit = RecordCustomerCredit {
        billing_account_ref: account.into(),
        credit_ref: "cust-credit".into(),
        source_ref: "credit-source".into(),
        money: Money::new(500, eur),
    };
    let credit_receipt = ledger.dispatch(10, "credit", &credit).await?;
    assert_eq!(
        accepted(&credit_receipt)?,
        accepted(&ledger.dispatch(11, "same-source", &credit).await?)?
    );

    let write_off = RecordWriteOff {
        billing_account_ref: account.into(),
        correction_ref: "corr-wo-1".into(),
        invoice_ref: invoice.into(),
        money: Money::new(500, eur),
        reason: "small_balance_write_off".into(),
    };
    accepted(&ledger.dispatch(12, "cmd-wo-1", &write_off).await?)?;
    let current = ledger
        .store
        .execute(&scope, read())
        .await
        .map_err(|p| p.title)?;
    assert_eq!(
        (current.total.minor, current.tax.minor, current.open.minor),
        (1549, 215, 770)
    );
    assert_eq!(
        (current.status.as_str(), current.revision),
        ("partially_paid", 5)
    );
    assert_eq!(current.snapshot, original.snapshot);
    assert_eq!(current.issued_at, original.issued_at);
    let amounts: Vec<_> = current
        .lines
        .iter()
        .map(|l| (l.amount.minor, l.tax.minor))
        .collect();
    assert_eq!(amounts, [(1191, 190), (358, 25)]);
    for (r, minor) in [("ob-b1", 591), ("ob-b2", 179)] {
        let debt = ledger
            .store
            .execute(
                &scope,
                ReadObligation {
                    account: account.into(),
                    reference: r.into(),
                },
            )
            .await
            .map_err(|p| p.title)?;
        assert_eq!(debt.open, Money::new(minor, eur));
    }
    let history = |account: &str| ReadInvoiceCorrections {
        account: account.into(),
        invoice_ref: invoice.into(),
    };
    let entries = ledger
        .store
        .execute(&scope, history(account))
        .await
        .map_err(|p| p.title)?;
    let kinds: Vec<_> = entries.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "obligation.adjusted.v1",
            "credit_note.issued.v1",
            "write_off.recorded.v1"
        ]
    );
    assert!(entries[0].issue_receipt_id.is_none());
    assert_eq!(entries[1].issue_receipt_id.as_ref(), Some(&issued.id));
    assert_eq!(entries[2].issue_receipt_id.as_ref(), Some(&issued.id));
    assert_eq!(entries[2].receipt_id, id(12)?);
    let evidence: serde_json::Value = entries[1].evidence.decode()?;
    assert_eq!(evidence["lines"], lines);
    let other = TenantScope::new(TENANT, "inst", "other-seller", "test")?;
    for (caller, acct) in [(&other, account), (&scope, "other-account")] {
        assert_eq!(
            ledger
                .store
                .execute(caller, history(acct))
                .await
                .expect_err("hidden original")
                .title,
            ProblemCode::ReferenceUnknown.as_str()
        );
    }
    let mark = MarkUncollectible {
        billing_account_ref: account.into(),
        invoice_ref: invoice.into(),
        reason_ref: "uncollectible".into(),
        authorization_ref: "operator-1".into(),
    };
    accepted(&ledger.dispatch(13, "mark-uncollectible", &mark).await?)?;
    let current = ledger
        .store
        .execute(&scope, read())
        .await
        .map_err(|p| p.title)?;
    assert_eq!(
        (current.status.as_str(), current.open.minor),
        ("uncollectible", 770)
    );

    let mut tx = ledger.store.begin_read(&scope).await?;
    let persisted: (i64, i64, String) = sqlx::query_as(
        "SELECT amount_minor,remaining_minor,source_ref FROM billium_customer_credit",
    )
    .fetch_one(tx.conn())
    .await?;
    assert_eq!(persisted, (500, 500, "credit-source".into()));
    let linked:i64=sqlx::query_scalar("SELECT count(*) FROM billium_receivable_correction c
        JOIN billium_outbox_event e ON e.receipt_id=c.receipt_id AND e.payload=c.evidence AND e.type=c.kind
        JOIN billium_idempotency_receipt r ON r.id=c.receipt_id AND r.outcome='accepted'").fetch_one(tx.conn()).await?;
    assert_eq!(linked, 3);
    let issue_source: String =
        sqlx::query_scalar("SELECT body FROM billium_invoice_issue_source WHERE receipt_id=$1")
            .bind(issued.id.as_str())
            .fetch_one(tx.conn())
            .await?;
    assert_eq!(
        JsonObject::parse(issue_source.as_bytes())?,
        JsonObject::encode(&json!({
            "invoice_ref":invoice,"billing_account_ref":account,"revision":3,"total_minor":"1549",
            "currency":"EUR","legal_document_ref":null
        }))?
    );
    tx.commit().await?;
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "correction smoke took {:?}",
        started.elapsed()
    );
    Ok(())
}
