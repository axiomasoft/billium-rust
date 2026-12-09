#![cfg(test)]

//! | Pinned donor | Scenario |
//! |---|---|
//! | Billium a3910f4 CallbackCustodyTest / ObservationPartitionCounterTest | root-a, RUB 1.00, one stable fact and first partition emission after queue redelivery |
use billium_core::ProblemCode;
use billium_execution::{
    ArchivedCallback, CallbackVerifier, DispatchPayment, MerchantRevision, PaymentAction,
    PaymentAttempt, PaymentDriver, ProviderOperation, ProviderOutcome, ReduceCallback,
    RegisterMerchant, Reservation, VerifiedCharge,
};
use billium_ledger::PaymentObservation;
use billium_ports::{CommandBus, PortFuture};
use billium_store_pg::{FinancialContext, PgExecution};
use billium_wire::{Ed25519Signer, Ed25519Verifier, sign_json, verify_json};
use execution_fixture::{QualifiedHost, command, installation};
use sha2::{Digest, Sha256};
use std::{
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/execution.rs"]
mod execution_fixture;
#[path = "support/receivables.rs"]
mod fixture;
mod support;

const RAW: &[u8] = br#"{"providerEventId":"event-a","operationRef":"root-a","stableEffectId":"cash-a","merchantAccountRef":"account-a","money":{"currency":"RUB","minor":"100"},"observedAt":"2026-11-17T00:00:00Z"}"#;

struct Provider {
    signature: String,
    verifier: Ed25519Verifier,
}

impl Provider {
    fn signed_fixture() -> Result<Self, Box<dyn Error>> {
        let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let kid = "fixture-merchant-a".to_owned();
        let verifier = Ed25519Verifier::new([(kid.clone(), key.verifying_key())].into());
        let signature = sign_json(&Ed25519Signer::new(kid, key), RAW)?;
        Ok(Self {
            signature,
            verifier,
        })
    }
}

impl PaymentDriver<FinancialContext> for Provider {
    fn perform<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a str,
        _: &'a PaymentAttempt,
    ) -> PortFuture<'a, ProviderOutcome> {
        Box::pin(async { Err(ProblemCode::LookupUnavailable.into()) })
    }
    fn find<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a str,
        _: &'a PaymentAttempt,
    ) -> PortFuture<'a, ProviderOutcome> {
        panic!("Callback recovery must not call the provider")
    }
}

impl CallbackVerifier<FinancialContext> for Provider {
    fn verify_charge<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        namespace: &'a str,
        merchant: &'a MerchantRevision,
        frame: &'a ArchivedCallback,
    ) -> PortFuture<'a, VerifiedCharge> {
        Box::pin(async move {
            assert_eq!(ctx.scope.parts().2, "seller-a");
            assert_eq!(namespace, "checkout");
            assert_eq!(merchant.revision_ref, "merchant-a");
            assert_eq!(frame.secure_payload_ref, "fixture-archive:1");
            if frame.payload_digest != format!("sha256:{:x}", Sha256::digest(RAW)) {
                return Err(ProblemCode::ObservationConflict.into());
            }
            let (_, verified) = verify_json(&self.verifier, &self.signature, RAW)
                .map_err(|_| ProblemCode::AuthDenied)?;
            Ok(verified
                .decode()
                .map_err(|_| ProblemCode::ValidationInvalid)?)
        })
    }
}

#[tokio::test]
async fn duplicate_queue_delivery_records_one_cash_effect_and_emission()
-> Result<(), Box<dyn Error>> {
    let pg = billium_testkit::TestPg19::shared()?;
    let start = Instant::now();
    let (store, scope, operator, worker, intent, lease) = installation(pg).await?;
    let provider = Arc::new(Provider::signed_fixture()?);
    let service = PgExecution::new(store.clone(), Some(Arc::new(QualifiedHost(lease.clone()))))
        .with_driver(provider.clone())
        .with_callback_verifier(provider);
    let register = RegisterMerchant {
        previous_revision_ref: None,
        merchant: lease.merchant,
        capacity: intent.money,
    };
    fixture::accepted(
        &service
            .dispatch(&operator, "register", command(1, register))
            .await
            .map_err(|p| p.title)?,
    )?;
    let reservation: Reservation = fixture::accepted(
        &service
            .dispatch(&worker, "reserve", command(2, intent.clone()))
            .await
            .map_err(|p| p.title)?,
    )?
    .decode()?;
    let pay = DispatchPayment {
        command: command(
            3,
            ProviderOperation {
                reservation_ref: reservation.reservation_ref,
                operation_ref: intent.operation_ref,
                action: PaymentAction::Execute,
                money: intent.money,
            },
        ),
        outcome_id: fixture::id(4)?,
    };
    assert_eq!(
        service
            .dispatch(&worker, "execute", pay)
            .await
            .unwrap_err()
            .code(),
        ProblemCode::LookupUnavailable
    );
    let frame = ArchivedCallback {
        merchant_revision_ref: "merchant-a".into(),
        secure_payload_ref: "fixture-archive:1".into(),
        provider_event_id: "event-a".into(),
        payload_digest: format!("sha256:{:x}", Sha256::digest(RAW)),
    };
    let queued = service
        .dispatch(&worker, "receive", command(5, frame.clone()))
        .await
        .map_err(|p| p.title)?;

    let mut tx = store.begin_read(&scope).await?;
    let before:(i64,i64) = sqlx::query_as("SELECT (SELECT count(*) FROM billium_execution_provider_evidence),(SELECT count(*) FROM billium_execution_cash_effect)").fetch_one(tx.conn()).await?;
    assert_eq!(before, (1, 0));
    let queued_payload: String = sqlx::query_scalar(
        "SELECT payload FROM billium_outbox_event WHERE type='execution.callback.queued.v1'",
    )
    .fetch_one(tx.conn())
    .await?;
    assert_eq!(queued_payload, fixture::accepted(&queued)?.canonical()?);
    let work: ReduceCallback = serde_json::from_str(&queued_payload)?;
    tx.commit().await?;
    let first = service
        .dispatch(&worker, "worker-a", command(6, work.clone()))
        .await
        .map_err(|p| p.title)?;
    let again = service
        .dispatch(&worker, "worker-b", command(7, work))
        .await
        .map_err(|p| p.title)?;
    assert!(!again.replayed);
    assert_eq!(first.result, again.result);
    let new_delivery = service
        .dispatch(&worker, "receive-again", command(8, frame))
        .await
        .map_err(|p| p.title)?;
    let other: ReduceCallback = fixture::accepted(&new_delivery)?.decode()?;
    let again = service
        .dispatch(&worker, "worker-c", command(9, other))
        .await
        .map_err(|p| p.title)?;
    assert_eq!(first.result, again.result);
    let mut tx = store.begin_read(&scope).await?;
    let (count,minor,emissions,confirmed):(i64,i64,i64,i64) = sqlx::query_as("SELECT count(*),sum(actual_minor)::bigint,
        (SELECT count(*) FROM billium_outbox_event WHERE type='payment.observation.v1'),
        (SELECT count(*) FROM billium_execution_attempt WHERE outcome='confirmed') FROM billium_execution_cash_effect").fetch_one(tx.conn()).await?;
    assert_eq!((count, minor, emissions, confirmed), (1, 100, 1, 1));
    let body: String = sqlx::query_scalar(
        "SELECT payload FROM billium_outbox_event WHERE type='payment.observation.v1'",
    )
    .fetch_one(tx.conn())
    .await?;
    assert_eq!(body, fixture::accepted(&first)?.canonical()?);
    let observation = PaymentObservation::decode(&body)?;
    assert_eq!(observation.captured_total.0, intent.money);
    assert_eq!(
        observation.receipt_ref(),
        "observation:remote-billium:root-a#1"
    );
    let payload: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(
        payload["sourceLineage"],
        "execution-lineage:714509dbb46c819a3030b2e939b8a7ae4a877474e478b944b4107be8cf802ff3"
    );
    assert_eq!(
        payload["partitionRef"],
        "execution-charge:5daa9257b398a1154201ca142d1ec6fc7913d56372d21bb58fffab1f2c6baa39"
    );
    assert_eq!(payload["sourceSequence"], 1);
    assert_eq!(
        payload["contentDigest"],
        billium_core::scan_json_strict(body.as_bytes())?.envelope_digest("contentDigest")?
    );
    tx.commit().await?;
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}
