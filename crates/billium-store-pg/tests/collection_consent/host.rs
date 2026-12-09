use super::*;

pub(super) struct HostGuard {
    pub(super) store: PgStore,
    pub(super) revoke_on_next_lookup: AtomicBool,
}

impl CollectionConsentGuard<FinancialContext> for HostGuard {
    fn current_authority<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        key: &'a ConsentKey,
    ) -> PortFuture<'a, HostConsentAuthority> {
        Box::pin(async move {
            if self.revoke_on_next_lookup.swap(false, Ordering::SeqCst) {
                TestPg19::shared()
                    .and_then(TestPg19::restart)
                    .map_err(|_| ProblemCode::LookupUnavailable)?;
                let bus = PgCollection::new(
                    self.store.clone(),
                    Arc::new(Self {
                        store: self.store.clone(),
                        revoke_on_next_lookup: AtomicBool::new(false),
                    }),
                );
                let operator = ExecutionContext::new(ctx.clone(), "payments", true)?;
                let receipt = bus
                    .dispatch(
                        &operator,
                        "revoke-during-egress",
                        command(70, revoke(key.clone(), TombstoneKind::HostCancelled)),
                    )
                    .await?;
                accepted(&receipt)?;
            }
            // Return stale affirmative host evidence to exercise the local guard.
            Ok(HostConsentAuthority {
                key: key.clone(),
                fence: ConsentFence {
                    source_revision: 1,
                    cancellation_generation: 0,
                },
                active: true,
            })
        })
    }
}

pub(super) struct Writer(pub(super) WriterLease);

impl WriterAdmission<FinancialContext> for Writer {
    fn verify<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a str,
        _: &'a PaymentIntent,
    ) -> PortFuture<'a, WriterLease> {
        Box::pin(async { Ok(self.0.clone()) })
    }
}

#[derive(Default)]
pub(super) struct Driver(pub(super) Mutex<Vec<PaymentAttempt>>);

impl PaymentDriver<FinancialContext> for Driver {
    fn perform<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a str,
        attempt: &'a PaymentAttempt,
    ) -> PortFuture<'a, ProviderOutcome> {
        Box::pin(async {
            self.0.lock().unwrap().push(attempt.clone());
            Ok(ProviderOutcome::Confirmed)
        })
    }

    fn find<'a>(
        &'a self,
        _: &'a FinancialContext,
        _: &'a str,
        attempt: &'a PaymentAttempt,
    ) -> PortFuture<'a, ProviderOutcome> {
        Box::pin(async move {
            assert_eq!(attempt.operation.operation_ref, "charge-20");
            assert!(
                self.0
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|sent| sent.attempt_ref != attempt.attempt_ref)
            );
            Ok(ProviderOutcome::Declined)
        })
    }
}
