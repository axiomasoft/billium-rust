#![cfg(test)]

//! | Pinned Billium source | Expected result |
//! |---|---|
//! | a3910f4 CollectionConsentTest / ConsentGuardRaceScenario / DispatchAuthority::verifyEgress | Revocation blocks renewal and a persisted permit is checked before sending. Original-owner refunds retain their merchant. |
use std::{
    error::Error,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use billium_collection::{
    AuthorizeCollection, CollectionAction, CollectionAuthorization, CollectionConsentGuard,
    ConsentBinding, ConsentFence, ConsentKey, ConsentPurpose, HostConsentAuthority,
    ReadCollectionBinding, ReadOriginalRefundRoute, RevokeConsent, TombstoneKind,
};
use billium_core::{DecimalId, Money, ProblemCode};
use billium_execution::{
    DispatchPayment, ExecutionCommand, MerchantRevision, PaymentAction, PaymentAttempt,
    PaymentDriver, PaymentIntent, ProviderOperation, ProviderOutcome, RegisterMerchant,
    Reservation, WriterAdmission, WriterLease,
};

use billium_platform::ExecutionRoute;
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_store_pg::{
    ExecutionContext, FinancialContext, PgCollection, PgExecution, PgStore, TenantScope,
};
use billium_testkit::TestPg19;

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/foreign_scopes.rs"]
mod isolation;
#[path = "support/receivables.rs"]
mod ledger_fixture;
#[path = "support/smoke_timer.rs"]
mod smoke_timer;
use smoke_timer::smoke;
mod support;
use ledger_fixture::{accepted, context, id};

fn evidence() -> String {
    format!("sha256:{}", "a".repeat(64))
}

fn command<C>(n: u64, input: C) -> ExecutionCommand<C> {
    ExecutionCommand {
        id: id(n).unwrap(),
        at: "2026-12-01T00:00:00Z".parse().unwrap(),
        input,
    }
}

fn revoke(key: ConsentKey, kind: TombstoneKind) -> CollectionAction {
    CollectionAction::Revoke(RevokeConsent {
        key,
        fence: ConsentFence {
            source_revision: 2,
            cancellation_generation: 1,
        },
        expected_guard_revision: Some(DecimalId::new(2).unwrap()),
        reason: "customer-revoked".into(),
        evidence_digest: evidence(),
        kind,
    })
}

#[path = "collection_consent/balance.rs"]
mod balance;
#[path = "collection_consent/host.rs"]
mod host;
#[path = "support/ledger.rs"]
mod ledger;
use host::{Driver, HostGuard, Writer};

#[tokio::test]
async fn revoked_consent_stops_new_debits_and_committed_permit_at_egress()
-> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "inst", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query("INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
        VALUES ('mod_01J00000000000000000000002',$1,'inst','execution','accepting',1,1,1),
               ('mod_01J00000000000000000000003',$1,'inst','collection','accepting',1,1,1)")
        .bind(support::TENANT).execute(setup.conn()).await?;
    setup.commit().await?;

    let ctx = context(&scope)?;
    let operator = ExecutionContext::new(ctx.clone(), "payments", true)?;
    let caller = ExecutionContext::new(ctx.clone(), "payments", false)?;
    let money = Money::new(700, "RUB".parse()?);
    let at = command(1, ()).at;
    let host = Arc::new(HostGuard {
        store: store.clone(),
        revoke_on_next_lookup: AtomicBool::new(false),
    });
    let collection = PgCollection::new(store.clone(), host.clone());
    let merchant = MerchantRevision {
        account_ref: "account-a".into(),
        revision_ref: "merchant-v1".into(),
        route: ExecutionRoute {
            executor_ref: "original-executor".into(),
            routing_epoch: DecimalId::new(1)?,
        },
        credential_revision_ref: "credential-v1".into(),
        credential_ref: "secret://vault/merchant-a".into(),
        driver_ref: "driver-a".into(),
        qualification_evidence_ref: "qualification-a".into(),
    };
    let driver = Arc::new(Driver::default());
    let execution = PgExecution::new(
        store.clone(),
        Some(Arc::new(Writer(WriterLease {
            lease_ref: "lease-a".into(),
            owner_session_ref: "owner-1".into(),
            authority_epoch: DecimalId::new(1)?,
            expires_at: "2099-12-01T00:00:00Z".parse()?,
            merchant: merchant.clone(),
        }))),
    )
    .with_collection_guard(host.clone())
    .with_driver(driver.clone());
    let receipt = execution
        .dispatch(
            &operator,
            "merchant",
            command(
                1,
                RegisterMerchant {
                    previous_revision_ref: None,
                    merchant: merchant.clone(),
                    capacity: Money::new(2000, money.currency),
                },
            ),
        )
        .await
        .map_err(|p| p.title)?;
    accepted(&receipt)?;

    let ledger = ledger::Ledger {
        store: store.clone(),
        ctx: ctx.clone(),
        at,
    };
    for (n, purpose, evidence_ref) in [
        (20, ConsentPurpose::RecurringCharge, "signed-consent"),
        (10, ConsentPurpose::DunningRetry, "mandate-a1"),
    ] {
        let (obligation_ref, other_debt) = balance::obligations(&ledger, n, money).await?;
        let key = ConsentKey {
            consent_ref: format!("consent-{n}"),
            billing_account_ref: other_debt.billing_account_ref,
            consent_version: DecimalId::new(2)?,
        };
        let binding = ConsentBinding {
            key: key.clone(),
            customer_ref: other_debt.customer_ref,
            payment_method_ref: "saved-method-a".into(),
            merchant_account_ref: merchant.account_ref.clone(),
            merchant_revision_ref: merchant.revision_ref.clone(),
            evidence_ref: evidence_ref.into(),
            evidence_digest: evidence(),
            fence: ConsentFence {
                source_revision: 1,
                cancellation_generation: 0,
            },
            supersedes_consent_version: Some(DecimalId::new(1)?),
            allowed_purposes: vec![purpose],
            allowed_currencies: vec![money.currency],
            per_charge_cap: Some(money),
            per_period_cap: Some(money),
            valid_from: "2000-01-01T00:00:00Z".parse()?,
            valid_until: None,
        };
        let mut expired = binding.clone();
        expired.key.consent_version = DecimalId::new(1)?;
        expired.supersedes_consent_version = None;
        expired.valid_until = Some("2001-01-01T00:00:00Z".parse()?);
        let old_key = expired.key.clone();
        let bind = async |seq, key: String, binding| {
            collection
                .dispatch(
                    &operator,
                    &key,
                    command(seq, CollectionAction::Bind(Box::new(binding))),
                )
                .await
        };
        accepted(
            &bind(n + 30, format!("expired-{n}"), expired)
                .await
                .map_err(|p| p.title)?,
        )?;
        let authorize = |key: &ConsentKey, operation_ref: String| {
            CollectionAction::Authorize(AuthorizeCollection {
                key: key.clone(),
                obligation_ref: obligation_ref.clone(),
                intent_ref: operation_ref.clone(),
                operation_ref,
                requested: Money::new(900, money.currency),
                purpose,
            })
        };
        let stale = |seq| command(seq, authorize(&old_key, format!("expired-charge-{n}")));
        let denied = collection
            .dispatch(&caller, &format!("expired-charge-{n}"), stale(n + 32))
            .await
            .map_err(|p| p.title)?;
        assert_eq!(
            accepted(&denied).err(),
            Some(ProblemCode::OperationFinancialHold)
        );
        accepted(
            &bind(n + 1, format!("current-{n}"), binding)
                .await
                .map_err(|p| p.title)?,
        )?;
        let denied = collection
            .dispatch(&caller, &format!("superseded-{n}"), stale(n + 33))
            .await;
        assert_eq!(
            denied
                .map_err(|p| p.code())
                .and_then(|r| accepted(&r).map(|_| ())),
            Err(ProblemCode::AuthDenied)
        );
        let competitor = PgCollection::new(fixture.connect().await?.1, host.clone());
        let keys = [format!("authorize-{n}"), format!("competing-{n}")];
        let (a, b) = tokio::join!(
            collection.dispatch(
                &caller,
                &keys[0],
                command(n + 2, authorize(&key, format!("charge-{n}")))
            ),
            competitor.dispatch(
                &caller,
                &keys[1],
                command(n + 34, authorize(&key, format!("charge-{n}")))
            ),
        );
        let receipts = [a.map_err(|p| p.title)?, b.map_err(|p| p.title)?];
        assert_eq!(
            receipts
                .iter()
                .filter_map(|r| accepted(r).err())
                .collect::<Vec<_>>(),
            [ProblemCode::OperationFinancialHold]
        );
        let auth: CollectionAuthorization = receipts
            .iter()
            .find_map(|r| accepted(r).ok())
            .ok_or("no authorized debit")?
            .decode()?;
        assert_eq!(auth.intent.money, money);
        let requested = CollectionAction::Authorize(AuthorizeCollection {
            key: key.clone(),
            obligation_ref: other_debt.obligation_ref,
            intent_ref: format!("excess-{n}"),
            operation_ref: format!("over-cap-{n}"),
            requested: Money::new(1, money.currency),
            purpose,
        });
        let excess = collection
            .dispatch(
                &caller,
                &format!("monthly-cap-{n}"),
                command(250 + n, requested),
            )
            .await
            .map_err(|p| p.title)?;
        assert_eq!(
            accepted(&excess).err(),
            Some(ProblemCode::OperationFinancialHold)
        );

        let receipt = smoke(execution.dispatch(
            &caller,
            &format!("reserve-{n}"),
            command(n + 3, auth.intent.clone()),
        ))
        .await?
        .map_err(|p| p.title)?;
        let root: Reservation = accepted(&receipt)?.decode()?;

        let send = |action, operation_ref: String, minor, step| DispatchPayment {
            command: command(
                n + step,
                ProviderOperation {
                    reservation_ref: root.reservation_ref.clone(),
                    operation_ref,
                    action,
                    money: Money::new(minor, money.currency),
                },
            ),
            outcome_id: id(n + step + 100).unwrap(),
        };
        let armed = n == 20;
        host.revoke_on_next_lookup.store(armed, Ordering::SeqCst);
        let result = execution
            .dispatch(
                &caller,
                &format!("dispatch-{n}"),
                send(
                    PaymentAction::Execute,
                    auth.intent.operation_ref,
                    money.minor,
                    4,
                ),
            )
            .await;
        if armed {
            assert_eq!(
                result.unwrap_err().code(),
                ProblemCode::OperationFinancialHold
            );
            let recovery =
                PgExecution::new(fixture.connect().await?.1, None).with_driver(driver.clone());
            let receipt = recovery
                .dispatch(
                    &caller,
                    &format!("dispatch-{n}"),
                    send(
                        PaymentAction::Execute,
                        format!("charge-{n}"),
                        money.minor,
                        8,
                    ),
                )
                .await
                .map_err(|p| p.title)?;
            let found: serde_json::Value = accepted(&receipt)?.decode()?;
            assert_eq!(found["outcome"], "declined");
        } else {
            accepted(&result.map_err(|p| p.title)?)?;
            let competitor = PgCollection::new(fixture.connect().await?.1, host.clone());
            let (left, right) = tokio::join!(
                collection.dispatch(
                    &operator,
                    "revoke-charged",
                    command(n + 5, revoke(key.clone(), TombstoneKind::ConsentRevoked))
                ),
                competitor.dispatch(
                    &operator,
                    "revoke-concurrent",
                    command(75, revoke(key.clone(), TombstoneKind::ConsentRevoked))
                ),
            );
            let outcomes = [left, right].map(|r| {
                r.map_err(|p| p.code())
                    .and_then(|r| accepted(&r).map(|_| ()))
            });
            assert!(matches!(
                outcomes,
                [Ok(()), Err(ProblemCode::IdempotencyConflict)]
                    | [Err(ProblemCode::IdempotencyConflict), Ok(())]
            ));
            let mut rotated = merchant.clone();
            rotated.revision_ref = "merchant-v2".into();
            rotated.credential_revision_ref = "credential-v2".into();
            rotated.route.executor_ref = "new-executor".into();
            let rotation = execution
                .dispatch(
                    &operator,
                    "rotate",
                    command(
                        80,
                        RegisterMerchant {
                            previous_revision_ref: Some(merchant.revision_ref.clone()),
                            merchant: rotated,
                            capacity: Money::new(2000, money.currency),
                        },
                    ),
                )
                .await
                .map_err(|p| p.title)?;
            accepted(&rotation)?;
            for scope in isolation::foreign_scopes(&scope)? {
                let outsider = ExecutionContext::new(context(&scope)?, "payments", false)?;
                assert_eq!(
                    collection
                        .execute(
                            &outsider,
                            ReadOriginalRefundRoute(root.reservation_ref.clone())
                        )
                        .await
                        .unwrap_err()
                        .code(),
                    ProblemCode::ReferenceUnknown
                );
            }
            let route = collection
                .execute(
                    &caller,
                    ReadOriginalRefundRoute(root.reservation_ref.clone()),
                )
                .await
                .map_err(|p| p.title)?;
            assert_eq!(
                (route.authorization_ref, route.merchant),
                (auth.id, merchant.clone())
            );
            let original = collection
                .execute(&caller, ReadCollectionBinding(root.reservation_ref.clone()))
                .await
                .map_err(|p| p.title)?;
            assert_eq!(original.evidence_ref, evidence_ref);
            assert_eq!(auth.purpose, purpose);
            assert_eq!(original.payment_method_ref, "saved-method-a");
            let refund = execution
                .dispatch(
                    &caller,
                    "refund-original",
                    send(PaymentAction::Refund, "refund-a".into(), 300, 6),
                )
                .await
                .map_err(|p| p.title)?;
            accepted(&refund)?;
        }
        let denied = collection
            .dispatch(
                &caller,
                &format!("future-{n}"),
                command(n + 7, authorize(&key, format!("future-charge-{n}"))),
            )
            .await
            .map_err(|p| p.title)?;
        assert_eq!(
            accepted(&denied).unwrap_err(),
            ProblemCode::OperationFinancialHold
        );
    }
    let mut tx = store.begin_read(&scope).await?;
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT a.operation_ref,a.outcome FROM billium_collection_dispatch_permit p
         JOIN billium_execution_attempt a ON a.id=p.attempt_ref ORDER BY a.operation_ref",
    )
    .fetch_all(tx.conn())
    .await?;
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM billium_outbox_event WHERE type='collection.dispatch.permitted.v1'",
    )
    .fetch_one(tx.conn())
    .await?;
    tx.commit().await?;
    assert_eq!(
        rows,
        vec![
            ("charge-10".into(), Some("confirmed".into())),
            ("charge-20".into(), Some("declined".into()))
        ]
    );
    assert_eq!(events, 2);
    let calls = driver.0.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].operation.action, PaymentAction::Execute);
    assert_eq!(calls[1].operation.action, PaymentAction::Refund);
    assert_eq!(calls[1].reservation.admission.merchant, merchant);
    Ok(())
}
