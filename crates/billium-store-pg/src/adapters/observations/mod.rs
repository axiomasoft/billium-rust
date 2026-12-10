mod projection;
mod read;
mod reconcile;

pub use reconcile::RefundReconciler;

use billium_core::{PrefixedUlid, ProblemCode, ProblemDetails, UtcTimestamp};
use billium_ledger::{
    PaymentObservation, PaymentObservationCommand, PaymentObservationResult, valid_digest,
};
use billium_platform::{CustodyDisposition, CustodyResult, InboxCommand, Observation};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};

use super::{
    control_receipt::with_prefix, publication::checked_destinations, query::problem,
    receipt::unavailable,
};
use crate::{InboxQuery, ObservationContext, PgInbox, PgStore};
use projection::PaymentProjection;

/// Host-authenticated origin evidence for one exact envelope.
pub struct ObservationProof {
    /// Digest of the authenticated payment.observation.v1.
    pub content_digest: String,
    /// Reference to the host's verified original-owner proof.
    pub proof_digest: String,
}

/// Trusted admission supplied separately from the received observation payload.
pub struct PaymentObservationContext {
    /// Financial authority and authenticated partition/owner selection.
    pub stream: ObservationContext,
    /// Required for qualified receives. Recovery uses the evidence saved at intake.
    pub proof: Option<ObservationProof>,
}

/// Production ledger receiver. Raw custody commits first. Each economic application claims
/// its receipt, updates the ledger and appends its publication in a fresh financial root.
pub struct PgPaymentObservations {
    store: PgStore,
    destinations: Vec<String>,
    now: UtcTimestamp,
}

impl PgPaymentObservations {
    /// Bind the restricted store, host instant for retries and configured outbox destinations.
    pub fn new(
        store: PgStore,
        now: UtcTimestamp,
        destinations: Vec<String>,
    ) -> Result<Self, ProblemCode> {
        Ok(Self {
            store,
            now,
            destinations: checked_destinations(destinations)?,
        })
    }
}

impl CommandBus<PaymentObservationCommand> for PgPaymentObservations {
    type Context = PaymentObservationContext;
    type Receipt = PaymentObservationResult;

    fn dispatch<'a>(
        &'a self,
        admission: &'a PaymentObservationContext,
        key: &'a str,
        command: PaymentObservationCommand,
    ) -> PortFuture<'a, Self::Receipt> {
        Box::pin(async move {
            let ctx = &admission.stream;
            if ctx.grant.channel != "payment.observation" {
                return Err(ProblemCode::AuthDenied.into());
            }
            let handler = PaymentProjection {
                owner: ctx.grant.origin.as_ref().map(|o| o.owner.as_str()),
                retry_at: self.now,
            };
            let mut inbox = PgInbox::new(self.store.clone(), handler)
                .with_event_destinations(self.destinations.clone())?;
            let PaymentObservationCommand::Receive { bytes } = command else {
                return Ok(PaymentObservationResult::Drained(
                    self.drain(&inbox, ctx).await?,
                ));
            };
            let scope = &ctx.financial.scope;
            let delivery = Observation::open(
                &bytes,
                &ctx.grant,
                (&scope.installation, &scope.seller, &scope.environment),
            )?;
            match (&ctx.grant.origin, &admission.proof) {
                (Some(_), Some(proof))
                    if proof.content_digest == delivery.content_digest
                        && valid_digest(&proof.proof_digest) =>
                {
                    inbox.proof_digest = Some(proof.proof_digest.clone());
                }
                (None, None) => {}
                _ => return Err(ProblemCode::AuthDenied.into()),
            }
            PaymentObservation::decode(&bytes)?;
            let candidate = PrefixedUlid::parse_with_prefix("ibx", key)
                .map_err(|_| ProblemCode::ValidationInvalid)?;
            let raw = inbox
                .dispatch(
                    ctx,
                    key,
                    InboxCommand::Receive {
                        partition_id: with_prefix(&candidate, "prt")?,
                        bytes,
                        application_id: None,
                    },
                )
                .await?;
            if raw.disposition == CustodyDisposition::Conflict {
                return Err(ProblemCode::ObservationConflict.into());
            }
            let id = raw.id.as_ref().ok_or(ProblemCode::LookupUnavailable)?;
            self.drain(&inbox, ctx).await?;
            let result = inbox.execute(ctx, ReadCustody(id.clone())).await?;
            match (result.status.as_deref(), result.result_ref) {
                (Some("applied"), Some(reference)) => {
                    Ok(PaymentObservationResult::Applied(reference))
                }
                (Some(status @ ("parked_gap" | "parked_dependency")), _) => {
                    Ok(PaymentObservationResult::parked(
                        &scope.installation,
                        &scope.seller,
                        &scope.environment,
                        status,
                    )?)
                }
                (Some("quarantined"), _) => Err(ProblemCode::ObservationConflict.into()),
                _ => Err(ProblemCode::LookupUnavailable.into()),
            }
        })
    }
}

impl PgPaymentObservations {
    async fn drain(
        &self,
        inbox: &PgInbox<PaymentProjection<'_>>,
        ctx: &ObservationContext,
    ) -> Result<usize, ProblemDetails> {
        let mut processed = 0;
        loop {
            let (id, retry) = if let Some(id) = inbox.execute(ctx, InboxQuery::Next).await? {
                (id, false)
            } else if let Some(id) = inbox.execute(ctx, ReadyRefund(self.now)).await? {
                (id, true)
            } else {
                return Ok(processed);
            };
            let ibx = PrefixedUlid::parse_with_prefix("ibx", &id)
                .map_err(|_| ProblemCode::LookupUnavailable)?;
            let cmd = with_prefix(&ibx, "cmd")?;
            let action = if retry {
                InboxCommand::Retry {
                    application_id: cmd,
                    now: self.now,
                }
            } else {
                InboxCommand::Drain(cmd)
            };
            let result = inbox.dispatch(ctx, &id, action).await?;
            if result.disposition != CustodyDisposition::Idle {
                processed += 1;
            }
        }
    }
}

struct ReadCustody(PrefixedUlid);
impl SemanticQuery<ReadCustody> for PgInbox<PaymentProjection<'_>> {
    type Context = ObservationContext;
    type Output = CustodyResult;
    fn execute<'a>(
        &'a self,
        ctx: &'a ObservationContext,
        query: ReadCustody,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_observation(&ctx.financial.scope, &ctx.grant.key()?, false)
                .await
                .map_err(problem)?;
            let (status, result_ref) =
                sqlx::query_as("SELECT status,result_ref FROM billium_inbox_message WHERE id=$1")
                    .bind(query.0.as_str())
                    .fetch_one(tx.conn())
                    .await
                    .map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(CustodyResult {
                disposition: CustodyDisposition::Received,
                id: Some(query.0),
                status: Some(status),
                result_ref,
            })
        })
    }
}

struct ReadyRefund(UtcTimestamp);
impl SemanticQuery<ReadyRefund> for PgInbox<PaymentProjection<'_>> {
    type Context = ObservationContext;
    type Output = Option<String>;
    fn execute<'a>(
        &'a self,
        ctx: &'a ObservationContext,
        query: ReadyRefund,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self
                .store
                .begin_observation(&ctx.financial.scope, &ctx.grant.key()?, false)
                .await
                .map_err(problem)?;
            // The referenced payment is extracted from the payload inside a materialized CTE so the
            // join to billium_observed_payment compares plain columns. Under FORCE RLS a join qual
            // over the non-leakproof jsonb operator cannot be an index condition, so the payment
            // table was scanned in full on every drain while any message was parked.
            let id = sqlx::query_scalar("WITH parked AS MATERIALIZED (
                    SELECT id, partition_id, source_sequence, source_authority, operation_ref, operation_revision,
                           payload::jsonb->>'originalPaymentRef' AS original_ref
                    FROM billium_inbox_message WHERE status='parked_dependency' AND retry_at <= $1::text::timestamptz)
                SELECT m.id FROM parked m JOIN billium_observed_payment p
                  ON p.source_authority=m.source_authority AND p.operation_ref=m.original_ref
                WHERE p.applied_revision IS NOT NULL
                  AND NOT EXISTS (SELECT FROM billium_inbox_message earlier WHERE earlier.partition_id=m.partition_id
                    AND earlier.operation_ref=m.operation_ref AND earlier.operation_revision<m.operation_revision AND earlier.status='parked_dependency')
                ORDER BY m.source_sequence LIMIT 1").bind(query.0.to_string()).fetch_optional(tx.conn()).await.map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(id)
        })
    }
}
