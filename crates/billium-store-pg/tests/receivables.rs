//! | Pinned donor | Scenario | Expected from the source |
//! |---|---|---|
//! | Billium a3910f4, InvoiceCommandsTest::test_draft_attaches_obligations_numbers_nothing_and_replays_by_business_identity | o1 and o2, in that order | 700 + 300 gross, 100 included tax, 900 subtotal, same business receipt under another key |
//! | Billium a3910f4, ledger migration 200003, billium_issue_invoice | Issue the unallocated draft and replay | issued revision 2, one publication, no legal number |
//! | Billium `a3910f4`, ReceivableFactMapper; AiFina `2ca8d48`, accounting.fact.v1 | Publish invoice through PgFinancialRunner | 1000 minor, one immutable projection, three pinned hashes, isolated seller |
use std::error::Error;

use billium_core::{Money, ProblemCode, UtcTimestamp};
use billium_ledger::{
    CreateInvoice, DueObligations, DuePolicy, InvoiceLineInput, IssueInvoice, ReadInvoice,
    ReadObligation, RecordObligation, prepare_command,
};
use billium_platform::JsonObject;
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{PgFinancialRunner, ReceivableHandler, TenantScope};
use billium_testkit::TestPg19;
use serde_json::json;

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/invoice_faults.rs"]
mod invoice_faults;
#[path = "support/publication.rs"]
mod publication;
mod support;
use support::{Fixture, TENANT};

#[path = "support/receivables.rs"]
mod ledger_fixture;
use ledger_fixture::{accepted, context, id};

#[tokio::test]
async fn record_draft_issue_and_replay_through_financial_bus() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;

    let fixture = Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(TENANT, "inst", "seller-a", "test")?;
    let store = store.with_accounting_export(
        scope.clone(),
        JsonObject::encode(&json!({"taxabilityClass":"STANDARD_TAXABLE","priceIncludesVat":true}))?,
    )?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let ctx = context(&scope)?;
    let at: UtcTimestamp = "2026-12-01T00:00:00Z".parse()?;
    let rub = "RUB".parse()?;
    let digest = format!("sha256:{}", "a".repeat(64));
    let record = PgFinancialRunner::new(
        store.clone(),
        ReceivableHandler::<RecordObligation>::new(at),
    );
    for (n, obligation_ref, minor) in [(1, "o1", 700), (2, "o2", 300)] {
        let input = RecordObligation {
            billing_account_ref: "account-a".into(),
            customer_ref: "customer-a".into(),
            component_ref: "component-a".into(),
            obligation_ref: obligation_ref.into(),
            basis_ref: format!("basis-{obligation_ref}"),
            money: Money::new(minor, rub),
            terms_digest: digest.clone(),
            price_version_ref: None,
            tax_snapshot_ref: None,
            due_policy: Some(DuePolicy {
                due_policy_version: "v1".into(),
                source_policy_ref: "policy-a".into(),
                source_policy_snapshot_digest: digest.clone(),
                due_at: Some(at),
                collection_eligible_at: None,
            }),
        };
        let original = record
            .dispatch(&ctx, obligation_ref, prepare_command(id(n)?, &input)?)
            .await
            .map_err(|p| p.title)?;
        let replay = record
            .dispatch(&ctx, obligation_ref, prepare_command(id(n + 10)?, &input)?)
            .await
            .map_err(|p| p.title)?;
        assert!(replay.replayed);
        assert_eq!((original.id, original.result), (replay.id, replay.result));
    }
    let draft = CreateInvoice {
        billing_account_ref: "account-a".into(),
        invoice_ref: "invoice-a".into(),
        customer_ref: "customer-a".into(),
        snapshot: Some(JsonObject::parse(br#"{"buyer":"customer-a"}"#)?),
        lines: [("o1", 100), ("o2", 0)]
            .into_iter()
            .map(|(r, t)| InvoiceLineInput {
                obligation_ref: r.into(),
                tax_minor: t,
                snapshot: None,
            })
            .collect(),
    };
    let create = PgFinancialRunner::new(store.clone(), ReceivableHandler::<CreateInvoice>::new(at));
    let original = create
        .dispatch(&ctx, "create-invoice-a", prepare_command(id(3)?, &draft)?)
        .await
        .map_err(|p| p.title)?;
    assert_eq!(
        accepted(&original)?,
        &JsonObject::encode(
            &json!({"receipt_ref":"invoice-create:invoice-a","invoice_ref":"invoice-a",
        "status":"draft","revision":1,"total_minor":"1000"})
        )?
    );
    let twin = create
        .dispatch(&ctx, "another-key", prepare_command(id(4)?, &draft)?)
        .await
        .map_err(|p| p.title)?;
    assert_eq!(original.result, twin.result);

    let issue = PgFinancialRunner::new(store.clone(), ReceivableHandler::<IssueInvoice>::new(at));
    let input = IssueInvoice {
        billing_account_ref: "account-a".into(),
        invoice_ref: "invoice-a".into(),
        expected_revision: Some(1),
    };
    let stale = IssueInvoice {
        billing_account_ref: input.billing_account_ref.clone(),
        invoice_ref: input.invoice_ref.clone(),
        expected_revision: Some(2),
    };
    let stale = issue
        .dispatch(&ctx, "stale", prepare_command(id(30)?, &stale)?)
        .await
        .map_err(|p| p.title)?;
    assert_eq!(accepted(&stale), Err(ProblemCode::InvoiceFrozen));

    invoice_faults::check(pg, &store, &ctx, &issue, &input).await?;
    publication::interrupt(
        pg,
        issue.dispatch(&ctx, "issue-invoice-a", prepare_command(id(5)?, &input)?),
    )
    .await?;
    let check = store
        .execute(
            &scope,
            ReadInvoice {
                account: "account-a".into(),
                reference: "invoice-a".into(),
            },
        )
        .await
        .map_err(|p| p.title)?;
    assert_eq!((check.status.as_str(), check.revision), ("draft", 1));
    let receipt = issue
        .dispatch(&ctx, "issue-invoice-a", prepare_command(id(5)?, &input)?)
        .await
        .map_err(|p| p.title)?;
    let replay = issue
        .dispatch(&ctx, "issue-invoice-a", prepare_command(id(6)?, &input)?)
        .await
        .map_err(|p| p.title)?;
    assert!(replay.replayed);
    assert_eq!(receipt.id, id(5)?);
    assert_eq!(receipt.id, replay.id);
    assert_eq!(receipt.result, replay.result);
    assert_eq!(
        accepted(&replay)?,
        &JsonObject::encode(
            &json!({"receipt_ref":"invoice-issue:invoice-a","invoice_ref":"invoice-a",
        "billing_account_ref":"account-a","status":"issued","revision":2,"total_minor":"1000","currency":"RUB","legal_document_ref":null})
        )?
    );
    let twin = issue
        .dispatch(&ctx, "issue-again", prepare_command(id(7)?, &input)?)
        .await
        .map_err(|p| p.title)?;
    assert_eq!(receipt.result, twin.result);
    let invoice = |account: &str| ReadInvoice {
        account: account.into(),
        reference: "invoice-a".into(),
    };
    let issued = store
        .execute(&scope, invoice("account-a"))
        .await
        .map_err(|p| p.title)?;
    assert_eq!((issued.status.as_str(), issued.revision), ("issued", 2));
    assert_eq!(issued.issued_at.map(|t| t.inner()), Some(at.inner()));
    assert_eq!(
        (issued.total, issued.subtotal, issued.tax),
        (
            Money::new(1000, rub),
            Money::new(900, rub),
            Money::new(100, rub)
        )
    );
    assert_eq!(issued.snapshot.canonical()?, r#"{"buyer":"customer-a"}"#);
    let mut actual = Vec::new();
    for line in issued.lines {
        let obligation = store
            .execute(
                &scope,
                ReadObligation {
                    account: "account-a".into(),
                    reference: line.obligation_ref.clone(),
                },
            )
            .await
            .map_err(|p| p.title)?;
        assert_eq!(obligation.invoice_ref.as_deref(), Some("invoice-a"));
        assert_eq!((obligation.revision, obligation.open), (2, line.amount));
        actual.push((line.obligation_ref, line.amount.minor, line.tax.minor));
    }
    assert_eq!(actual, [("o1".into(), 700, 100), ("o2".into(), 300, 0)]);
    let due = |after| DueObligations {
        account: "account-a".into(),
        as_of: at,
        limit: 1,
        after,
    };
    let first = store
        .execute(&scope, due(None))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(first.obligations[0].obligation_ref, "o1");
    let last = store
        .execute(&scope, due(first.next))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(last.obligations[0].obligation_ref, "o2");
    assert!(last.next.is_none());
    let other = TenantScope::new(TENANT, "inst", "seller-b", "test")?;
    for (caller, account) in [(&scope, "account-b"), (&other, "account-a")] {
        assert_eq!(
            store
                .execute(caller, invoice(account))
                .await
                .expect_err("hidden invoice")
                .title,
            ProblemCode::ReferenceUnknown.as_str()
        );
    }
    let mut tx = store.begin_read(&scope).await?;
    let publications: Vec<(String, i64)> = sqlx::query_as(
        "SELECT type,count(*) FROM billium_outbox_event GROUP BY type ORDER BY type",
    )
    .fetch_all(tx.conn())
    .await?;
    assert_eq!(
        publications,
        [
            ("invoice.issued.v1".into(), 1),
            ("obligation.created.v1".into(), 2)
        ]
    );
    let evidence: Vec<(String, String)> =
        sqlx::query_as("SELECT receipt_id,body FROM billium_invoice_issue_source")
            .fetch_all(tx.conn())
            .await?;
    assert_eq!(evidence,[(id(5)?.to_string(),r#"{"billing_account_ref":"account-a","currency":"RUB","invoice_ref":"invoice-a","legal_document_ref":null,"revision":2,"total_minor":"1000"}"#.into())]);
    // A replay by either identity must retain exactly the first envelope and source reference.
    let facts: Vec<(String, String, String, Vec<u8>)> = sqlx::query_as(
        "SELECT f.source_fact_ref,f.digest,f.economic_sha256,f.envelope
        FROM billium_accounting_fact f JOIN billium_idempotency_receipt r ON r.id=f.receipt_id
        JOIN billium_outbox_event e ON e.id=f.event_id AND e.receipt_id=r.id
        WHERE r.id=$1 AND r.outcome='accepted'",
    )
    .bind(id(5)?.as_str())
    .fetch_all(tx.conn())
    .await?;
    assert_eq!(facts.len(), 1);
    let (source, transport, economic, envelope) = &facts[0];
    assert_eq!(
        source,
        "sha256:7f52e2f992e54f1ae93b1a906aec728c8f945db278736feca0ad4a9de94eade4"
    );
    assert_eq!(
        transport,
        "sha256:2f06cde088b8fe29bcb67e674d3e7abfdaf4a8b707712d6696a97de138159a5b"
    );
    assert_eq!(
        economic,
        "sha256:6f8658dfa992e7f4db3eceedff9c3d5b94a072dafe97e6c9291f69e3df089087"
    );
    let envelope: serde_json::Value = serde_json::from_slice(envelope)?;
    assert_eq!(envelope["digest"], transport.as_str());
    assert_eq!(
        envelope["money"],
        json!({"amount":"10.00","currency":"RUB"})
    );
    let fact_count: i64 = sqlx::query_scalar("SELECT count(*) FROM billium_accounting_fact")
        .fetch_one(tx.conn())
        .await?;
    assert_eq!(fact_count, 1);
    tx.commit().await?;
    let mut hidden = store.begin_read(&other).await?;
    let visible: i64 = sqlx::query_scalar("SELECT count(*) FROM billium_accounting_fact")
        .fetch_one(hidden.conn())
        .await?;
    assert_eq!(visible, 0);
    hidden.commit().await?;
    for (n, r, currency) in [
        (40, "shared", "RUB"),
        (41, "left", "RUB"),
        (42, "right", "RUB"),
        (43, "euro", "EUR"),
    ] {
        let input = RecordObligation {
            billing_account_ref: "account-a".into(),
            customer_ref: "customer-a".into(),
            component_ref: "line".into(),
            obligation_ref: r.into(),
            basis_ref: r.into(),
            money: Money::new(1, currency.parse()?),
            terms_digest: digest.clone(),
            price_version_ref: None,
            tax_snapshot_ref: None,
            due_policy: None,
        };
        let receipt = record
            .dispatch(&ctx, r, prepare_command(id(n)?, &input)?)
            .await
            .map_err(|p| p.title)?;
        accepted(&receipt)?;
    }
    let proposal = |reference: &str, second: &str| CreateInvoice {
        invoice_ref: reference.into(),
        billing_account_ref: "account-a".into(),
        customer_ref: "customer-a".into(),
        snapshot: None,
        lines: ["shared", second]
            .map(|r| InvoiceLineInput {
                obligation_ref: r.into(),
                tax_minor: 0,
                snapshot: None,
            })
            .into(),
    };
    let mixed = create
        .dispatch(
            &ctx,
            "mixed",
            prepare_command(id(44)?, &proposal("mixed", "euro"))?,
        )
        .await;
    assert_eq!(mixed.err(), Some(ProblemCode::MoneyCurrencyMismatch.into()));
    let (_, second) = fixture.connect().await?;
    let peer = PgFinancialRunner::new(second, ReceivableHandler::<CreateInvoice>::new(at));
    let (a, b) = tokio::join!(
        create.dispatch(
            &ctx,
            "left",
            prepare_command(id(45)?, &proposal("inv-left", "left"))?
        ),
        peer.dispatch(
            &ctx,
            "right",
            prepare_command(id(46)?, &proposal("inv-right", "right"))?
        )
    );
    let (a, b) = (a.map_err(|p| p.title)?, b.map_err(|p| p.title)?);
    let (invoice, orphan) = match (accepted(&a), accepted(&b)) {
        (Ok(_), Err(ProblemCode::InvoiceFrozen)) => ("inv-left", "right"),
        (Err(ProblemCode::InvoiceFrozen), Ok(_)) => ("inv-right", "left"),
        _ => return Err("expected one overlapping draft to win".into()),
    };
    for r in ["shared", orphan, "euro"] {
        let debt = store
            .execute(
                &scope,
                ReadObligation {
                    account: "account-a".into(),
                    reference: r.into(),
                },
            )
            .await
            .map_err(|p| p.title)?;
        assert_eq!(
            debt.invoice_ref.as_deref(),
            (r == "shared").then_some(invoice)
        );
        assert_eq!(debt.open.minor, 1);
    }
    Ok(())
}
