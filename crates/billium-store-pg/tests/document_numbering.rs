//! PHP numbering characterization through PostgreSQL and the production command bus.
#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/foreign_scopes.rs"]
mod isolation;
#[path = "support/ledger.rs"]
mod ledger;
#[path = "support/receivables.rs"]
mod ledger_fixture;
#[path = "document_numbering/legacy.rs"]
mod legacy;
#[path = "document_numbering/render.rs"]
mod render;
#[path = "support/smoke_timer.rs"]
mod smoke_timer;
use smoke_timer::smoke;
mod support;

use std::error::Error;

use billium_core::{DecimalId, Money, PrefixedUlid, ProblemCode, RoundingMode, UtcTimestamp};
use billium_documents::{
    DocumentCommand, DocumentFinalization, DocumentLine, DocumentProfile, DocumentSeries,
    DocumentType, IssueDocumentCreditNote, IssueInvoiceDocument, IssueLegalDocument, LegalDocument,
    ReadLegalDocument, ReadNumberJournal, SeriesPeriodPolicy,
};
use billium_ledger::{
    CreateInvoice, CreditNoteLine, CreditNoteMode, InvoiceLineInput, IssueCreditNote, IssueInvoice,
    RecordObligation,
};
use billium_platform::JsonObject;
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{FinancialContext, PgDocuments, TenantScope};
use billium_testkit::TestPg19;
use ledger::Ledger;
use ledger_fixture::{accepted, context, id};
use serde::Deserialize;
use serde_json::json;

const ACCOUNT: &str = "account-1";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Approval {
    approved_snapshot_digest: String,
}

fn entity(prefix: &str, n: u64) -> Result<PrefixedUlid, billium_core::UlidError> {
    PrefixedUlid::from_parts(prefix, 0, 0, n)
}

fn command<T>(
    n: u64,
    at: UtcTimestamp,
    input: T,
) -> Result<DocumentCommand<T>, billium_core::UlidError> {
    Ok(DocumentCommand {
        id: id(n)?,
        at,
        input,
    })
}

fn approved_snapshot(
    n: u64,
    kind: DocumentType,
    economic_ref: String,
    line: DocumentLine,
) -> Result<DocumentFinalization, Box<dyn Error>> {
    Ok(DocumentFinalization {
        finalization_ref: entity("fin", n)?,
        document_type: kind,
        economic_ref,
        basis_revision: DecimalId::new(1)?,
        basis_digest: format!("sha256:{}", "a".repeat(64)),
        profile_ref: entity("dpr", 1)?,
        profile_version: DecimalId::new(1)?,
        buyer_snapshot: JsonObject::encode(&json!({"legalName":"Buyer"}))?,
        terms_snapshot: JsonObject::encode(&json!({"payment":"immediate"}))?,
        tax_snapshot: JsonObject::encode(&json!({"evidenceRef":"approved-tax"}))?,
        rounding_mode: RoundingMode::HalfUp,
        lines: vec![line],
    })
}

async fn approve(
    docs: &PgDocuments,
    ctx: &FinancialContext,
    at: UtcTimestamp,
    n: u64,
    snapshot: DocumentFinalization,
    series: u64,
) -> Result<IssueLegalDocument, Box<dyn Error>> {
    let finalization_ref = snapshot.finalization_ref.clone();
    let key = format!("approve-{n}");
    let receipt = docs
        .dispatch(ctx, &key, command(n, at, snapshot)?)
        .await
        .map_err(|p| format!("{key}: {}", p.title))?;
    let approval: Approval = accepted(&receipt)?.decode()?;
    Ok(IssueLegalDocument {
        legal_document_ref: entity("doc", n)?,
        document_revision: DecimalId::new(1)?,
        finalization_ref,
        approved_snapshot_digest: approval.approved_snapshot_digest,
        series_ref: entity("ser", series)?,
        period_key: "2026".into(),
    })
}

async fn draft(
    ledger: &Ledger,
    docs: &PgDocuments,
    n: u64,
) -> Result<IssueInvoiceDocument, Box<dyn Error>> {
    let currency = "RUB".parse()?;
    let obligation_ref = format!("obligation-{n}");
    let invoice_ref = format!("invoice-{n}");
    let obligation = RecordObligation {
        billing_account_ref: ACCOUNT.into(),
        obligation_ref: obligation_ref.clone(),
        basis_ref: format!("basis-{n}"),
        customer_ref: "buyer-1".into(),
        component_ref: "item".into(),
        money: Money::new(12_000, currency),
        terms_digest: format!("sha256:{}", "a".repeat(64)),
        price_version_ref: None,
        tax_snapshot_ref: None,
        due_policy: None,
    };
    accepted(&ledger.dispatch(n, &obligation_ref, &obligation).await?)?;
    let invoice = CreateInvoice {
        billing_account_ref: ACCOUNT.into(),
        invoice_ref: invoice_ref.clone(),
        customer_ref: "buyer-1".into(),
        lines: vec![InvoiceLineInput {
            obligation_ref: obligation_ref.clone(),
            tax_minor: 2_000,
            snapshot: None,
        }],
        snapshot: None,
    };
    accepted(&ledger.dispatch(n + 10, &invoice_ref, &invoice).await?)?;
    let snapshot = approved_snapshot(
        n,
        DocumentType::Invoice,
        invoice_ref.clone(),
        DocumentLine {
            obligation_ref,
            net: Money::new(10_000, currency),
            tax: Money::new(2_000, currency),
        },
    )?;
    let document = approve(docs, &ledger.ctx, ledger.at, n + 20, snapshot, 1).await?;
    Ok(IssueInvoiceDocument {
        document,
        ledger: IssueInvoice {
            billing_account_ref: ACCOUNT.into(),
            invoice_ref,
            expected_revision: Some(1),
        },
    })
}

#[tokio::test]
async fn issues_consecutive_numbers_and_rolls_back_after_allocation() -> Result<(), Box<dyn Error>>
{
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let (_, second_store) = fixture.connect().await?;
    let scope = TenantScope::new(
        support::TENANT,
        "documents-installation",
        "seller-a",
        "test",
    )?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
         VALUES ('mod_01J00000000000000000000002',current_setting('billium.tenant_id'),
                 current_setting('billium.installation_ref'),'documents','accepting',1,1,1)",
    ).execute(setup.conn()).await?;
    setup.commit().await?;

    let ledger = Ledger {
        store: store.clone(),
        ctx: context(&scope)?,
        at: "2026-12-01T10:00:00Z".parse()?,
    };
    let docs = PgDocuments::new(store.clone()).with_event_destinations(vec!["billing".into()])?;
    let second_docs = PgDocuments::new(second_store.clone());
    let at = ledger.at;
    let ctx = &ledger.ctx;
    let revision = DecimalId::new(1)?;
    let profile = DocumentProfile {
        profile_ref: entity("dpr", 1)?,
        version: revision,
        legal_entity_revision: revision,
        supported_types: vec![DocumentType::Invoice, DocumentType::CreditNote],
        seller_snapshot: JsonObject::encode(&json!({"legalName":"Seller"}))?,
    };
    accepted(
        &docs
            .dispatch(ctx, "profile", command(100, at, profile)?)
            .await
            .map_err(|p| p.title)?,
    )?;
    for (n, kind, prefix) in [
        (1, DocumentType::Invoice, "INV"),
        (2, DocumentType::CreditNote, "CN"),
    ] {
        let series = DocumentSeries {
            series_ref: entity("ser", n)?,
            document_type: kind,
            period_key: "2026".into(),
            period_policy: SeriesPeriodPolicy::Yearly,
            timezone: "Europe/Moscow".into(),
            prefix: prefix.into(),
            padding: 6,
            legal_entity_revision: revision,
        };
        accepted(
            &docs
                .dispatch(ctx, prefix, command(100 + n, at, series)?)
                .await
                .map_err(|p| p.title)?,
        )?;
    }

    let next = legacy::validated_next_number(pg).await?;
    let mut tx = store.begin_write(&scope).await?;
    assert_eq!(sqlx::query("UPDATE billium_document_series SET next_number=$1 WHERE series_ref=$2 AND period_key='2026' AND next_number=1")
        .bind(next).bind(entity("ser",1)?.as_str()).execute(tx.conn()).await?.rows_affected(),1);
    tx.commit().await?;
    let first = draft(&ledger, &docs, 1).await?;
    let second = draft(&ledger, &docs, 2).await?;
    let third = draft(&ledger, &docs, 3).await?;
    let encoded = JsonObject::encode(&third)?;
    let mut stale: IssueInvoiceDocument = encoded.decode()?;
    stale.ledger.expected_revision = Some(2);
    let mut altered: IssueInvoiceDocument = encoded.decode()?;
    altered.document.approved_snapshot_digest = format!("sha256:{}", "b".repeat(64));
    for (n, key, issue) in [
        (47, "stale-draft", stale),
        (48, "changed-snapshot", altered),
    ] {
        let receipt = docs
            .dispatch(ctx, key, command(n, at, issue)?)
            .await
            .map_err(|p| p.title)?;
        assert_eq!(accepted(&receipt).err(), Some(ProblemCode::InvoiceFrozen));
    }
    let (a, b) = tokio::join!(
        docs.dispatch(ctx, "issue-1", command(41, at, first)?),
        second_docs.dispatch(ctx, "issue-2", command(42, at, second)?),
    );
    let a: LegalDocument = accepted(&a.map_err(|p| p.title)?)?.decode()?;
    let b: LegalDocument = accepted(&b.map_err(|p| p.title)?)?.decode()?;
    let mut numbers = [
        a.number.legal_number.as_str(),
        b.number.legal_number.as_str(),
    ];
    numbers.sort_unstable();
    // a3910f4 DocumentsCharacterizationTest::test_legal_document_issue_numbering_receipt_display_metadata_and_void.
    assert_eq!(numbers, ["INV-2026-003010", "INV-2026-003011"]);
    assert_eq!(
        (a.subtotal.minor, a.tax.minor, a.total.minor),
        (10_000, 2_000, 12_000)
    );

    let mut third = third;
    let third_ref = std::mem::replace(
        &mut third.document.legal_document_ref,
        a.legal_document_ref.clone(),
    );
    let saved = JsonObject::encode(&third)?;
    assert_eq!(
        docs.dispatch(ctx, "abort-after-number", command(43, at, third)?)
            .await
            .err(),
        Some(ProblemCode::IdempotencyConflict.into()),
    );
    let mut third: IssueInvoiceDocument = saved.decode()?;
    third.document.legal_document_ref = third_ref;
    let retry = JsonObject::encode(&third)?;
    let third: LegalDocument = accepted(
        &docs
            .dispatch(ctx, "issue-3", command(44, at, third)?)
            .await
            .map_err(|p| p.title)?,
    )?
    .decode()?;
    assert_eq!(third.number.legal_number, "INV-2026-003012");
    pg.restart()?;
    let restarted = PgDocuments::new(fixture.connect().await?.1);
    let replay = smoke(restarted.dispatch(
        ctx,
        "issue-3",
        command(46, at, retry.decode::<IssueInvoiceDocument>()?)?,
    ))
    .await?
    .map_err(|p| p.title)?;
    assert!(replay.replayed);
    assert_eq!(accepted(&replay)?.decode::<LegalDocument>()?, third);
    let journal = docs
        .execute(
            &scope,
            ReadNumberJournal {
                series_ref: entity("ser", 1)?,
                period_key: "2026".into(),
            },
        )
        .await
        .map_err(|p| p.title)?;
    assert_eq!(
        journal
            .iter()
            .map(|n| n.number.sequence_number.get())
            .collect::<Vec<_>>(),
        [3010, 3011, 3012]
    );

    let currency = a.total.currency;
    let snapshot = approved_snapshot(
        4,
        DocumentType::CreditNote,
        "credit-1".into(),
        DocumentLine {
            obligation_ref: "obligation-1".into(),
            net: Money::new(5_000, currency),
            tax: Money::new(1_000, currency),
        },
    )?;
    let credit = IssueDocumentCreditNote {
        document: approve(&docs, ctx, at, 24, snapshot, 2).await?,
        original_legal_document_ref: a.legal_document_ref.clone(),
        ledger: IssueCreditNote {
            billing_account_ref: ACCOUNT.into(),
            credit_note_ref: "credit-1".into(),
            invoice_ref: a.economic_ref.clone(),
            mode: CreditNoteMode::OpenOnly,
            lines: vec![CreditNoteLine {
                obligation_ref: "obligation-1".into(),
                money: Money::new(6_000, currency),
            }],
            reason: "partial credit".into(),
            legal_document_ref: None,
        },
    };
    let credit: LegalDocument = accepted(
        &docs
            .dispatch(ctx, "credit-1", command(45, at, credit)?)
            .await
            .map_err(|p| p.title)?,
    )?
    .decode()?;
    assert_eq!(
        credit.original_legal_document_ref.as_ref(),
        Some(&a.legal_document_ref)
    );
    assert_eq!(credit.number.legal_number, "CN-2026-000001");
    let encoded = serde_json::to_value(&credit)?;
    assert_eq!(
        encoded["billiumLegalDocId"].as_str(),
        Some(credit.billium_legal_doc_id.to_string().as_str())
    );
    assert_eq!(
        docs.execute(&scope, ReadLegalDocument(credit.legal_document_ref.clone()))
            .await
            .map_err(|p| p.title)?,
        Some(credit)
    );
    for foreign in isolation::foreign_scopes(&scope)? {
        assert!(
            docs.execute(&foreign, ReadLegalDocument(a.legal_document_ref.clone()))
                .await
                .map_err(|p| p.title)?
                .is_none()
        );
        assert!(
            docs.execute(
                &foreign,
                ReadNumberJournal {
                    series_ref: entity("ser", 1)?,
                    period_key: "2026".into()
                }
            )
            .await
            .map_err(|p| p.title)?
            .is_empty()
        );
    }
    let foreign = TenantScope::new(
        support::TENANT,
        "documents-installation",
        "seller-b",
        "test",
    )?;
    assert_eq!(
        docs.execute(&foreign, ReadLegalDocument(a.legal_document_ref.clone()))
            .await
            .map_err(|p| p.title)?,
        None
    );

    let mut tx = store.begin_read(&scope).await?;
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM billium_invoice_issue_source),
                (SELECT count(*) FROM billium_receivable_correction),
                (SELECT count(*) FROM billium_outbox_event WHERE type='documents.legal_document.issued.v1'),
                (SELECT count(*) FROM billium_idempotency_receipt WHERE id=$1)",
    )
    .bind(id(43)?.as_str()).fetch_one(tx.conn()).await?;
    tx.commit().await?;
    assert_eq!(counts, (3, 1, 4, 0));
    render::smoke(&store, &second_store, ctx, at, &a).await?;
    Ok(())
}
