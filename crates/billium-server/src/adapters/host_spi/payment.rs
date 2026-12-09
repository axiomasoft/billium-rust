use std::{collections::BTreeMap, error::Error, sync::Arc};

use billium_core::ProblemCode;
use billium_execution::{
    ArchivedCallback, CallbackVerifier, MerchantRevision, PaymentAction, PaymentAttempt,
    PaymentDriver, PaymentIntent, ProviderOutcome, VerifiedCharge, WriterAdmission, WriterLease,
};
use billium_ports::PortFuture;
use billium_store_pg::{ExecutionContext, FinancialContext, PgExecution, PgStore};
use serde::Deserialize;

use super::transport::{Call, Endpoint, EndpointConfig, Transport};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PaymentConfig {
    namespace: String,
    #[serde(default)]
    manage: bool,
    active: String,
    writer: EndpointConfig,
    drivers: BTreeMap<String, DriverConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DriverConfig {
    endpoint: EndpointConfig,
    actions: Vec<PaymentAction>,
}

struct Driver {
    endpoint: Endpoint,
    actions: Vec<PaymentAction>,
}

struct Payments {
    transport: Arc<Transport>,
    writer: Endpoint,
    drivers: BTreeMap<String, Driver>,
}

impl PaymentConfig {
    pub(super) fn build(
        self,
        transport: Arc<Transport>,
        store: &PgStore,
        context: &FinancialContext,
    ) -> Result<(PgExecution, ExecutionContext), Box<dyn Error>> {
        if !self.drivers.contains_key(&self.active)
            || self.drivers.iter().any(|(key, driver)| {
                !billium_platform::valid_reference(key) || driver.actions.is_empty()
            })
        {
            return Err("invalid host SPI payment driver registry".into());
        }
        let drivers = self
            .drivers
            .into_iter()
            .map(|(key, entry)| {
                Ok((
                    key,
                    Driver {
                        endpoint: entry.endpoint.build()?,
                        actions: entry.actions,
                    },
                ))
            })
            .collect::<Result<_, Box<dyn Error>>>()?;
        let host = Arc::new(Payments {
            transport,
            writer: self.writer.build()?,
            drivers,
        });
        Ok((
            PgExecution::new(store.clone(), Some(host.clone()))
                .with_active_driver(self.active)
                .with_driver(host.clone())
                .with_callback_verifier(host),
            ExecutionContext::new(context.clone(), &self.namespace, self.manage)?,
        ))
    }
}

impl Payments {
    fn driver(&self, merchant: &MerchantRevision) -> Result<&Driver, ProblemCode> {
        self.drivers
            .get(&merchant.driver_ref)
            .ok_or(ProblemCode::CapabilityUnsupported)
    }

    fn effect<'a>(
        &'a self,
        context: &'a FinancialContext,
        namespace: &'a str,
        attempt: &'a PaymentAttempt,
        operation: &'static str,
    ) -> PortFuture<'a, ProviderOutcome> {
        Box::pin(async move {
            let merchant = &attempt.reservation.admission.merchant;
            let call = Call {
                operation,
                scope: context.into(),
                binding: &merchant.driver_ref,
                namespace: Some(namespace),
                idempotency_key: Some(attempt.attempt_ref.as_str()),
            };
            Ok(self
                .transport
                .invoke(&self.driver(merchant)?.endpoint, call, attempt)
                .await?)
        })
    }
}

impl PaymentDriver<FinancialContext> for Payments {
    fn supports(&self, merchant: &MerchantRevision, action: PaymentAction) -> bool {
        self.driver(merchant)
            .is_ok_and(|driver| driver.actions.contains(&action))
    }

    fn perform<'a>(
        &'a self,
        context: &'a FinancialContext,
        namespace: &'a str,
        attempt: &'a PaymentAttempt,
    ) -> PortFuture<'a, ProviderOutcome> {
        self.effect(context, namespace, attempt, "payment.perform")
    }

    fn find<'a>(
        &'a self,
        context: &'a FinancialContext,
        namespace: &'a str,
        attempt: &'a PaymentAttempt,
    ) -> PortFuture<'a, ProviderOutcome> {
        self.effect(context, namespace, attempt, "payment.find")
    }
}

impl WriterAdmission<FinancialContext> for Payments {
    fn verify<'a>(
        &'a self,
        context: &'a FinancialContext,
        namespace: &'a str,
        intent: &'a PaymentIntent,
    ) -> PortFuture<'a, WriterLease> {
        Box::pin(async move {
            let session = context
                .session
                .as_ref()
                .ok_or(ProblemCode::RecoveryRequired)?;
            let call = Call {
                operation: "payment.admit",
                scope: context.into(),
                binding: "writer",
                namespace: Some(namespace),
                idempotency_key: None,
            };
            let lease: WriterLease = self
                .transport
                .invoke(
                    &self.writer,
                    call,
                    serde_json::json!({
                        "intent": intent,
                        "ownerSessionRef": session.owner_session_ref,
                        "authorityEpoch": session.authority_epoch.to_string(),
                    }),
                )
                .await?;
            self.driver(&lease.merchant)?;
            Ok(lease)
        })
    }
}

impl CallbackVerifier<FinancialContext> for Payments {
    fn verify_charge<'a>(
        &'a self,
        context: &'a FinancialContext,
        namespace: &'a str,
        merchant: &'a MerchantRevision,
        evidence: &'a ArchivedCallback,
    ) -> PortFuture<'a, VerifiedCharge> {
        Box::pin(async move {
            let call = Call {
                operation: "payment.verifyCallback",
                scope: context.into(),
                binding: &merchant.driver_ref,
                namespace: Some(namespace),
                idempotency_key: None,
            };
            Ok(self
                .transport
                .invoke(
                    &self.driver(merchant)?.endpoint,
                    call,
                    serde_json::json!({
                        "merchant": merchant, "evidence": evidence,
                    }),
                )
                .await?)
        })
    }
}
