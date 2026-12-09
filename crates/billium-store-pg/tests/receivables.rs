//! | Pinned donor | Scenario | Expected from the source |
//! |---|---|---|
//! | Billium a3910f4, InvoiceCommandsTest::test_draft_attaches_obligations_numbers_nothing_and_replays_by_business_identity | o1 and o2, in that order | 700 + 300 gross, 100 included tax, 900 subtotal, same business receipt under another key |
//! | Billium a3910f4, ledger migration 200003, billium_issue_invoice | Issue the unallocated draft and replay | issued revision 2, one publication, no legal number |
use std::{
    error::Error,
    time::{Duration, Instant},
};

use billium_core::{Money, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_ledger::{
    CreateInvoice, DueObligations, DuePolicy, InvoiceLineInput, IssueInvoice, ReadInvoice,
    ReadObligation, RecordObligation, prepare_command,
};
use billium_platform::{CommandReceipt, JsonObject, ReceiptResult};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{
    AdoptedSession, FinancialContext, PgFinancialRunner, ReceivableHandler, TenantScope,
};
use billium_testkit::TestPg19;
use serde_json::json;

#[path = "support/active_session.rs"]
mod active_session;
mod support;
use support::{Fixture, TENANT};

fn id(n: u64) -> Result<PrefixedUlid, billium_core::UlidError> {
    PrefixedUlid::from_parts("cmd", 0, 0, n)
}

fn accepted(receipt: &CommandReceipt) -> Result<&JsonObject, ProblemCode> {
    match &receipt.result {
        ReceiptResult::Accepted { body, .. } => Ok(body),
        ReceiptResult::Refused(refusal) => Err(refusal.problem),
    }
}

#[tokio::test]
async fn record_draft_issue_and_replay_through_financial_bus() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let started = Instant::now();
    let fixture = Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(TENANT, "inst", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let ctx = FinancialContext {
        scope: scope.clone(),
        session: Some(AdoptedSession {
            scope: scope.clone(),
            owner_session_ref: "owner-1".into(),
            deployment_generation: 1,
            attachment_generation: 1,
            authority_epoch: 1,
            expires_at: "2099-12-01T00:00:00Z".parse()?,
            epoch: 1,
            certificate: "certificate:1".into(),
        }),
    };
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
    tx.commit().await?;
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "receivables smoke took {:?}",
        started.elapsed()
    );
    Ok(())
}
