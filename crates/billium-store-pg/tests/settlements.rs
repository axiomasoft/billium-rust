//! | Pinned donor | Scenario | Verified through the PG financial bus |
//! |---|---|---|
//! | Billium a3910f4 AllocationCommandsTest::test_allocation_moves_counters_in_the_routine_emits_one_event_and_replays_by_identity | a1 + a2 on obligation-a | 3000 + 7000 RUB minor settle 10000. Reversing a2 restores 7000. |
//! | AllocationCommandsTest::test_prepaid_customer_credit_worked_example | credit-a, p1, p2 | A 5000 credit covering 2000 + 3000 has zero remaining. |
//! | ReallocatePaymentTest::test_credit_note_mode_reverses_last_first_places_the_overshoot_and_closes_the_debt | refund/1 | A 3000 refund releases the latest placement and credits the reopened debt. |
use billium_core::{Money, PrefixedUlid, ProblemCode, scan_json_strict};
use billium_ledger::*;
use billium_platform::{JsonObject, ObservationGrant};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{
    ObservationContext, PaymentObservationContext, PgPaymentObservations, TenantScope,
};
use billium_testkit::TestPg19;
use serde_json::{Value, json};
use std::{
    error::Error,
    time::{Duration, Instant},
};

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/isolation.rs"]
mod isolation;
#[path = "support/ledger.rs"]
mod ledger;
#[path = "support/receivables.rs"]
mod ledger_fixture;
mod support;
use ledger::Ledger;
use ledger_fixture::{accepted, context};

const ACCOUNT: &str = "account-a";
const AUTHORITY: &str = "embedded-commerz";
const DEBT: &str = "obligation-a";
fn payment(op: &str) -> ReadPaymentStatus {
    ReadPaymentStatus {
        operation_ref: op.into(),
        source_authority: AUTHORITY.into(),
    }
}
fn source(op: &str) -> AllocationSource {
    AllocationSource::Payment {
        operation_ref: op.into(),
        source_authority: AUTHORITY.into(),
    }
}
async fn observe(
    ledger: &Ledger,
    sequence: i64,
    op: &str,
    revision: i64,
    refunded: &str,
) -> Result<(), Box<dyn Error>> {
    let template = include_str!("fixtures/apply-gap-parked-then-drained.jsonl")
        .lines()
        .next()
        .ok_or("missing source observation")?;
    let mut observation: Value = serde_json::from_str(template)?;
    observation["capturedTotal"]["amount"] = json!("100.00");
    observation["refundedTotal"]["amount"] = json!(refunded);
    observation["eventId"] = json!(format!("01JBX5Q0Z8M3N4P7R9S2{sequence:06}"));
    observation["operationRef"] = json!(op);
    observation["operationRevision"] = json!(revision);
    observation["sourceSequence"] = json!(sequence);
    observation["contentDigest"] = json!(
        scan_json_strict(observation.to_string().as_bytes())?.envelope_digest("contentDigest")?
    );
    let ctx = PaymentObservationContext {
        proof: None,
        stream: ObservationContext {
            financial: context(&ledger.ctx.scope)?,
            grant: ObservationGrant {
                channel: "payment.observation".into(),
                source: AUTHORITY.into(),
                lineage: "L1".into(),
                partition: "part-1".into(),
                origin: None,
            },
        },
    };
    let id = PrefixedUlid::from_parts("ibx", 1, 0, sequence.try_into()?)?;
    let result = PgPaymentObservations::new(ledger.store.clone(), ledger.at, vec![])?
        .dispatch(
            &ctx,
            id.as_str(),
            PaymentObservationCommand::Receive {
                bytes: JsonObject::encode(&observation)?.canonical()?,
            },
        )
        .await
        .map_err(|p| p.title)?;
    assert!(matches!(result, PaymentObservationResult::Applied(_)));
    Ok(())
}

#[tokio::test]
async fn payments_and_credit_settle_and_reverse_through_the_financial_bus()
-> Result<(), Box<dyn Error>> {
    let currency = "RUB".parse()?;
    let rub = |minor| Money::new(minor, currency);
    let pg = TestPg19::shared()?;
    let start = Instant::now();
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "inst-test", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let ledger = Ledger {
        store,
        ctx: context(&scope)?,
        at: "2026-12-01T00:00:00Z".parse()?,
    };
    let debt = RecordObligation {
        billing_account_ref: ACCOUNT.into(),
        obligation_ref: DEBT.into(),
        basis_ref: "basis-a".into(),
        customer_ref: "buyer".into(),
        component_ref: "line".into(),
        money: rub(10000),
        terms_digest: format!("sha256:{:064x}", 1),
        price_version_ref: None,
        tax_snapshot_ref: None,
        due_policy: None,
    };
    accepted(&ledger.dispatch(1, "obligation", &debt).await?)?;
    accepted(
        &ledger
            .dispatch(
                2,
                "intent",
                &DeclareSettlementIntent {
                    billing_account_ref: ACCOUNT.into(),
                    business_intent_ref: "intent-a".into(),
                    currency: rub(0).currency,
                    obligation_refs: vec![DEBT.into()],
                    policy_version: "pro_rata_open/1".into(),
                },
            )
            .await?,
    )?;
    accepted(
        &ledger
            .dispatch(
                3,
                "create",
                &CreateInvoice {
                    billing_account_ref: ACCOUNT.into(),
                    invoice_ref: "inv-a".into(),
                    customer_ref: "buyer".into(),
                    snapshot: None,
                    lines: vec![InvoiceLineInput {
                        obligation_ref: DEBT.into(),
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
                4,
                "issue",
                &IssueInvoice {
                    billing_account_ref: ACCOUNT.into(),
                    invoice_ref: "inv-a".into(),
                    expected_revision: Some(1),
                },
            )
            .await?,
    )?;
    observe(&ledger, 1, "pay-a", 1, "0.00").await?;
    observe(&ledger, 2, "pay-b", 1, "0.00").await?;
    let allocation = |reference: &str, minor, source| Allocate {
        billing_account_ref: ACCOUNT.into(),
        allocation_ref: reference.into(),
        obligation_ref: DEBT.into(),
        money: rub(minor),
        source,
        cause: "manual".into(),
    };
    let read = || ReadInvoice {
        account: ACCOUNT.into(),
        reference: "inv-a".into(),
    };
    for (n, op, key, minor, open, status) in [
        (5, "pay-a", "a1", 3000, 7000, "partially_paid"),
        (6, "pay-b", "a2", 7000, 0, "paid"),
    ] {
        let a = allocation(key, minor, source(op));
        let result = ledger.dispatch(n, key, &a).await?;
        assert_eq!(
            accepted(&result)?,
            accepted(
                &ledger
                    .dispatch(n + 20, &format!("{key}-replay"), &a)
                    .await?
            )?
        );
        let invoice = ledger
            .store
            .execute(&scope, read())
            .await
            .map_err(|p| p.title)?;
        assert_eq!((invoice.open, invoice.status.as_str()), (rub(open), status));
    }
    let reversal = ReverseAllocation {
        billing_account_ref: ACCOUNT.into(),
        reversal_ref: "r1".into(),
        original_entry_ref: "allocation:a2".into(),
        cause: "correction".into(),
        remainder: None,
    };
    accepted(&ledger.dispatch(7, "reverse", &reversal).await?)?;
    let debt = ledger
        .store
        .execute(
            &scope,
            ReadObligation {
                account: ACCOUNT.into(),
                reference: DEBT.into(),
            },
        )
        .await
        .map_err(|p| p.title)?;
    assert_eq!(debt.open, rub(7000));
    let receipts = ledger
        .store
        .execute(&scope, AllocationByOperation(payment("pay-b")))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(receipts.len(), 3);
    assert!(
        receipts.iter().any(
            |r| r.decode::<Value>().expect("receipt")["reverses_receipt_ref"] == "allocation:a2"
        )
    );
    let balance = ledger
        .store
        .execute(&scope, payment("pay-b"))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(
        (balance.captured, balance.allocated, balance.spendable()?),
        (rub(10000), rub(0), rub(10000))
    );

    let credit = RecordCustomerCredit {
        billing_account_ref: ACCOUNT.into(),
        credit_ref: "credit-a".into(),
        source_ref: "prepaid".into(),
        money: rub(5000),
    };
    accepted(&ledger.dispatch(8, "prepaid", &credit).await?)?;
    let prepaid = || AllocationSource::CustomerCredit {
        credit_ref: "credit-a".into(),
    };
    for (n, key, minor) in [(9, "p1", 2000), (10, "p2", 2999)] {
        accepted(
            &ledger
                .dispatch(n, key, &allocation(key, minor, prepaid()))
                .await?,
        )?;
    }
    let (_, second) = fixture.connect().await?;
    let peer = Ledger {
        store: second,
        ctx: context(&scope)?,
        at: ledger.at,
    };
    let left = allocation("last-left", 1, prepaid());
    let right = allocation("last-right", 1, prepaid());
    let (a, b) = tokio::join!(
        ledger.dispatch(40, "last-left", &left),
        peer.dispatch(41, "last-right", &right)
    );
    let (a, b) = (a?, b?);
    match (accepted(&a), accepted(&b)) {
        (Ok(_), Err(ProblemCode::AllocationExceedsAvailable))
        | (Err(ProblemCode::AllocationExceedsAvailable), Ok(_)) => {}
        results => panic!("last minor spent incorrectly: {results:?}"),
    }
    assert_eq!(
        accepted(
            &ledger
                .dispatch(11, "p3", &allocation("p3", 1, prepaid()))
                .await?
        ),
        Err(ProblemCode::AllocationExceedsAvailable)
    );
    accepted(
        &ledger
            .dispatch(12, "a3", &allocation("a3", 2000, source("pay-a")))
            .await?,
    )?;
    let advisory = ledger
        .store
        .execute(
            &scope,
            ReadRefundAuthorization {
                payment: payment("pay-a"),
                requested: Some(rub(8000)),
            },
        )
        .await
        .map_err(|p| p.title)?;
    assert_eq!(
        (
            advisory.allowed,
            advisory.normal_capacity,
            advisory.required_reallocation
        ),
        (true, rub(10000), rub(3000))
    );
    let legacy = billium_store_pg::PgFinancialRunner::new(
        peer.store.clone(),
        billium_store_pg::LegacyReallocation::new(AUTHORITY.into(), ledger.at),
    );
    let prepare = |n| {
        billium_ledger::prepare_command(
            ledger_fixture::id(n).unwrap(),
            &json!({"paymentRef":"pay-a","policyVersion":"refund/1","mode":"credit_note"}),
        )
    };
    let (observed, concurrent) = tokio::join!(
        observe(&ledger, 3, "pay-a", 2, "80.00"),
        legacy.dispatch(&peer.ctx, "race-refund", prepare(13)?)
    );
    observed?;
    let (refund_key, result) = match concurrent {
        Ok(receipt) => ("race-refund", receipt),
        Err(problem) if problem.code() == ProblemCode::ValidationInvalid => (
            "latest-refund",
            legacy
                .dispatch(&peer.ctx, "latest-refund", prepare(45)?)
                .await
                .map_err(|p| p.title)?,
        ),
        Err(problem) => return Err(problem.title.into()),
    };
    let body: Value = accepted(&result)?.decode()?;
    assert_eq!(
        body["reversals"][0]["reverses_receipt_ref"],
        "allocation:a3"
    );
    assert_eq!(body["reversals"][1]["remainder_minor"], "2000");
    assert_eq!(
        body["credit_notes"].as_array().expect("issued notes").len(),
        2
    );
    let invoice = ledger
        .store
        .execute(&scope, read())
        .await
        .map_err(|p| p.title)?;
    assert_eq!((invoice.open, invoice.status.as_str()), (rub(0), "paid"));
    let foreign = TenantScope::new(support::TENANT, "inst-test", "seller-b", "test")?;
    assert_eq!(
        ledger
            .store
            .execute(&foreign, payment("pay-a"))
            .await
            .expect_err("hidden charge")
            .title,
        ProblemCode::ReferenceUnknown.as_str()
    );
    let mut tx = ledger.store.begin_read(&scope).await?;
    let evidence:(i64,i64,i64)=sqlx::query_as("SELECT count(DISTINCT a.posted_seq),count(DISTINCT r.id),count(DISTINCT e.id)
        FROM billium_allocation a JOIN billium_idempotency_receipt r ON r.id=a.receipt_id AND r.outcome='accepted'
        JOIN billium_outbox_event e ON e.receipt_id=r.id").fetch_one(tx.conn()).await?;
    assert_eq!(evidence, (9, 8, 9));
    tx.commit().await?;
    eprintln!("Settlement smoke after PG readiness: {:?}", start.elapsed());
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "settlement smoke took {:?}",
        start.elapsed()
    );
    observe(&ledger, 4, "pay-a", 3, "100.00").await?;
    let refund = ReallocatePayment {
        refunded_minor: 10_000,
        mode: ReallocationMode::Reversal,
        source_authority: AUTHORITY.into(),
        payment_ref: "pay-a".into(),
        policy_version: "refund/1".into(),
    };
    let credit_note = IssueCreditNote {
        billing_account_ref: ACCOUNT.into(),
        credit_note_ref: "race-note".into(),
        invoice_ref: "inv-a".into(),
        mode: CreditNoteMode::ReverseAllocations,
        reason: "price-correction".into(),
        legal_document_ref: None,
        lines: vec![CreditNoteLine {
            obligation_ref: DEBT.into(),
            money: rub(1),
        }],
    };
    let (refund_result, note_result) = tokio::join!(
        ledger.dispatch(42, "release-refund", &refund),
        peer.dispatch(43, "release-credit", &credit_note)
    );
    let refund_result = refund_result?;
    let note_result = note_result?;
    let refund_body: Value = accepted(&refund_result)?.decode()?;
    let note_body: Value = accepted(&note_result)?.decode()?;
    let released = note_body["lines"][0]["released_minor"]
        .as_str()
        .ok_or("missing release")?
        .parse::<i64>()?;
    assert!([0, 1].contains(&released));
    assert_eq!(refund_body["excess_minor"], (2000 - released).to_string());
    pg.restart()?;
    let (_, restarted) = fixture.connect().await?;
    let recovered = Ledger {
        store: restarted,
        ctx: context(&scope)?,
        at: ledger.at,
    };
    let replayed_refund = legacy
        .dispatch(&peer.ctx, refund_key, prepare(46)?)
        .await
        .map_err(|p| p.title)?;
    assert!(replayed_refund.replayed);
    assert_eq!(
        (replayed_refund.id, replayed_refund.result),
        (result.id, result.result)
    );
    let replay = recovered
        .dispatch(44, "release-credit", &credit_note)
        .await?;
    assert!(replay.replayed);
    assert_eq!(
        (replay.id, replay.result),
        (note_result.id, note_result.result)
    );
    let balance = recovered
        .store
        .execute(&scope, payment("pay-a"))
        .await
        .map_err(|p| p.title)?;
    assert_eq!((balance.allocated, balance.spendable()?), (rub(0), rub(0)));
    assert_eq!(
        recovered
            .store
            .execute(&scope, read())
            .await
            .map_err(|p| p.title)?
            .open,
        rub(1999)
    );
    isolation::assert_isolated(
        &recovered.store,
        &scope,
        isolation::tables![
            "billium_allocation",
            "billium_obligation",
            "billium_observed_payment",
            "billium_customer_credit",
            "billium_invoice",
            "billium_payment_revision",
        ],
    )
    .await?;
    Ok(())
}
