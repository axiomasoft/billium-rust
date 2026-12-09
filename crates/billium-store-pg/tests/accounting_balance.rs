//! AiFina 2ca8d48, SEAM-BIL-ACC62-RECON-002: partial settlement at cursor 10450.
use billium_core::Money;
use billium_finbridge::ReadBalance;
use billium_ledger::{
    Allocate, AllocationSource, CreateInvoice, InvoiceLineInput, IssueInvoice,
    RecordCustomerCredit, RecordObligation,
};
use billium_platform::JsonObject;
use billium_ports::SemanticQuery;
use billium_store_pg::TenantScope;
use billium_testkit::TestPg19;
use serde_json::{Value, json};
use std::error::Error;

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/historical_fact.rs"]
mod historical_fact;
#[path = "support/ledger.rs"]
mod ledger;
#[path = "support/receivables.rs"]
mod ledger_fixture;
mod support;
use ledger_fixture::{accepted, context};

#[tokio::test]
async fn checkpoint_matches_journal_and_consumer_registers() -> Result<(), Box<dyn Error>> {
    let v: Value =
        serde_json::from_slice(include_bytes!("fixtures/SEAM-BIL-ACC62-RECON-002.json"))?;
    let commands = &v["commands"];
    let money = |value: &Value| serde_json::from_value::<Money>(value.clone());
    let capture = money(&commands[0]["facts"]["grossMinor"])?;
    let invoice = money(&commands[1]["facts"]["grossMinor"])?;
    let allocation = money(&commands[2]["facts"]["allocatedGrossMinor"])?;
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(
        support::TENANT,
        "inst_cloud_ru1",
        "seller_example_ooo",
        "test",
    )?;
    let store = store.with_accounting_export(
        scope.clone(),
        JsonObject::encode(&json!(
            {"taxabilityClass":"STANDARD_TAXABLE","priceIncludesVat":true}
        ))?,
    )?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let ledger = ledger::Ledger {
        ctx: context(&scope)?,
        store,
        at: "2026-01-01T08:00:00Z".parse()?,
    };
    let examples: Vec<Value> = serde_json::from_slice(include_bytes!(
        "../../../contracts/finbridge/fact_v1_examples.json"
    ))?;
    let mut historical = examples
        .into_iter()
        .find(|f| f["factType"] == "payment.captured")
        .ok_or("missing capture")?;
    historical["cursorSeq"] = commands[0]["facts"]["cursorSeq"].clone();
    historical["money"] = serde_json::to_value(billium_core::MoneyWire(capture))?;
    historical["money"]["amount"] = json!("100000.0");
    historical_fact::seed(&ledger.store, &scope, historical).await?;
    accepted(
        &ledger
            .dispatch(
                1,
                "obligation",
                &RecordObligation {
                    billing_account_ref: "account".into(),
                    customer_ref: "buyer".into(),
                    component_ref: "subscription".into(),
                    obligation_ref: "annual".into(),
                    basis_ref: "basis".into(),
                    money: invoice,
                    terms_digest: format!("sha256:{:064x}", 1),
                    due_policy: None,
                    price_version_ref: None,
                    tax_snapshot_ref: None,
                },
            )
            .await?,
    )?;
    accepted(
        &ledger
            .dispatch(
                2,
                "draft",
                &CreateInvoice {
                    billing_account_ref: "account".into(),
                    customer_ref: "buyer".into(),
                    invoice_ref: "invoice".into(),
                    snapshot: None,
                    lines: vec![InvoiceLineInput {
                        obligation_ref: "annual".into(),
                        tax_minor: 0,
                        snapshot: None,
                    }],
                },
            )
            .await?,
    )?;
    accepted(
        &ledger
            .dispatch(
                3,
                "issue",
                &IssueInvoice {
                    billing_account_ref: "account".into(),
                    invoice_ref: "invoice".into(),
                    expected_revision: Some(1),
                },
            )
            .await?,
    )?;
    accepted(
        &ledger
            .dispatch(
                4,
                "prepaid",
                &RecordCustomerCredit {
                    billing_account_ref: "account".into(),
                    credit_ref: "credit".into(),
                    source_ref: "capture".into(),
                    money: capture,
                },
            )
            .await?,
    )?;
    accepted(
        &ledger
            .dispatch(
                5,
                "allocation",
                &Allocate {
                    billing_account_ref: "account".into(),
                    allocation_ref: "partial".into(),
                    obligation_ref: "annual".into(),
                    source: AllocationSource::CustomerCredit {
                        credit_ref: "credit".into(),
                    },
                    money: allocation,
                    cause: "settlement".into(),
                },
            )
            .await?,
    )?;

    pg.restart()?;
    let (_, reader) = fixture.connect().await?;
    let mut tx = reader.begin_read(&scope).await?;
    let (billed, paid, placed): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT (body::jsonb->>'total_minor')::bigint FROM billium_invoice_issue_source),
                (SELECT amount_minor FROM billium_customer_credit),
                (SELECT sum(placed_minor-reversed_minor)::bigint FROM billium_allocation)",
    )
    .fetch_one(tx.conn())
    .await?;
    let checkpoints: Vec<i64> =
        sqlx::query_scalar("SELECT cursor_seq FROM billium_balance_checkpoint ORDER BY cursor_seq")
            .fetch_all(tx.conn())
            .await?;
    assert_eq!(checkpoints, [10449, 10450]);
    tx.commit().await?;
    let registers = &v["expected_registers"];
    let gl = &registers["aifinaGlSnapshot"];
    let subledger = &registers["billiumSubledgerSnapshot"];
    let result = &registers["reconciliationResult"];
    let at_cursor_seq = registers["atCursorSeq"]
        .as_str()
        .ok_or("missing register cursor")?
        .parse()?;
    let snap = reader
        .execute(
            &scope,
            ReadBalance {
                at_cursor_seq,
                currency: capture.currency,
            },
        )
        .await
        .map_err(|p| p.title)?;
    let snap = serde_json::to_value(snap)?;
    let component = |key: &str| -> Result<i64, Box<dyn Error>> {
        Ok(snap[key]
            .as_str()
            .ok_or("missing balance component")?
            .parse()?)
    };
    let ar = component("openReceivablesMinor")?;
    let cash = component("unappliedCashMinor")?;
    assert_eq!((ar, cash), (billed - placed, paid - placed));
    assert_eq!(
        (ar, cash),
        (
            money(&subledger["openArMinor"])?.minor,
            money(&subledger["unappliedCashMinor"])?.minor
        )
    );
    assert_eq!(component("openExposuresMinor")?, 0);
    assert_eq!(
        snap["digest"],
        "sha256:86145a94abb0f6b28147ffd26a188d155d19f5ed1795531d57392a969ce0f359"
    );
    let deltas = |posted_ar, posted_cash, fx, held_ar, held_cash| {
        (
            ar - (posted_ar - fx) - held_ar,
            cash - posted_cash - held_cash,
        )
    };
    let posted_ar = money(&gl["saldoDt62_01Minor"])?.minor;
    let posted_cash = money(&gl["saldoKt62_02Minor"])?.minor;
    assert_eq!(
        deltas(
            posted_ar,
            posted_cash,
            money(&gl["netFxReval62_01Minor"])?.minor,
            money(&subledger["quarantineArDeltaMinor"])?.minor,
            money(&subledger["quarantineCashDeltaMinor"])?.minor
        ),
        (
            money(&result["delta62_01Minor"])?.minor,
            money(&result["delta62_02Minor"])?.minor
        )
    );
    assert_eq!(deltas(posted_ar + 11, posted_cash - 7, 0, 0, 0), (-11, 7));
    assert_eq!(deltas(posted_ar + 11, posted_cash - 7, 11, 0, 7), (0, 0));
    Ok(())
}
