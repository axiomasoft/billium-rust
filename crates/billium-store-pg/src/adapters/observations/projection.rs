use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_ledger::{PaymentDecision, PaymentObservation, PaymentRevision};
use billium_platform::{
    CustodyHandler, FinancialTransaction, InboxEffect, JsonObject, Observation, OutboxEvent,
};
use serde_json::json;
use sqlx::Row;

use crate::{
    TenantTx,
    adapters::{control_receipt::with_prefix, receipt::unavailable},
};

pub(super) struct PaymentProjection<'a> {
    pub owner: Option<&'a str>,
    pub retry_at: UtcTimestamp,
}

impl CustodyHandler<TenantTx> for PaymentProjection<'_> {
    const MODULES: &'static [&'static str] = &["ledger"];

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &PrefixedUlid,
        delivery: &Observation,
        bytes: &str,
    ) -> Result<InboxEffect, ProblemCode> {
        // Raw platform custody can predate the ledger installation. Classify an invalid
        // stored payload so that subsequent contiguous deliveries can still be applied.
        let Ok(o) = PaymentObservation::decode(bytes) else {
            return Ok(InboxEffect::Quarantined);
        };
        let proof: Option<String> = sqlx::query_scalar(
            "SELECT proof_digest FROM billium_inbox_message WHERE external_event_id=$1",
        )
        .bind(&delivery.event_id)
        .fetch_one(tx.conn())
        .await
        .map_err(unavailable)?;
        if self.owner.is_some() != proof.is_some() {
            return Ok(InboxEffect::Quarantined);
        }

        // Serialize effect admission against a no-effect closure of this same intent.
        let intent: Option<String> = sqlx::query_scalar(
            "SELECT status FROM billium_settlement_intent WHERE business_intent_ref=$1 FOR UPDATE",
        )
        .bind(&o.business_intent_ref)
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?;
        // Lock the original charge before a refund. Reconciliation takes the same lock.
        let mut parent_id = None;
        if let Some(reference) = &o.original_payment_ref {
            let parent = sqlx::query("SELECT id,owner_namespace,provider_account_ref,currency,parent_id,applied_revision
                FROM billium_observed_payment WHERE source_authority=$1 AND operation_ref=$2 FOR UPDATE")
                .bind(&o.source_authority).bind(reference).fetch_optional(tx.conn()).await.map_err(unavailable)?;
            let Some(parent) = parent else {
                return Ok(InboxEffect::ParkedDependency(self.retry_at));
            };
            if parent
                .try_get::<Option<&str>, _>("parent_id")
                .map_err(unavailable)?
                .is_some()
                || parent
                    .try_get::<Option<&str>, _>("owner_namespace")
                    .map_err(unavailable)?
                    != self.owner
                || parent
                    .try_get::<&str, _>("provider_account_ref")
                    .map_err(unavailable)?
                    != o.provider_account_ref
                || parent.try_get::<&str, _>("currency").map_err(unavailable)?
                    != o.currency.as_str()
            {
                return Ok(InboxEffect::Quarantined);
            }
            if parent
                .try_get::<Option<i64>, _>("applied_revision")
                .map_err(unavailable)?
                .is_none()
            {
                return Ok(InboxEffect::ParkedDependency(self.retry_at));
            }
            parent_id = Some(parent.try_get::<String, _>("id").map_err(unavailable)?);
        }

        sqlx::query("INSERT INTO billium_observed_payment (id,source_authority,operation_ref,parent_id,
                owner_namespace,provider_account_ref,business_intent_ref,currency) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
                ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,source_authority,operation_ref) DO NOTHING")
            .bind(with_prefix(cmd,"pay")?.as_str()).bind(&o.source_authority).bind(&o.operation_ref).bind(&parent_id)
            .bind(self.owner).bind(&o.provider_account_ref).bind(&o.business_intent_ref).bind(o.currency.as_str())
            .execute(tx.conn()).await.map_err(unavailable)?;
        let payment = sqlx::query("SELECT * FROM billium_observed_payment WHERE source_authority=$1 AND operation_ref=$2 FOR UPDATE")
            .bind(&o.source_authority).bind(&o.operation_ref).fetch_one(tx.conn()).await.map_err(unavailable)?;
        if payment
            .try_get::<Option<&str>, _>("owner_namespace")
            .map_err(unavailable)?
            != self.owner
            || payment
                .try_get::<Option<String>, _>("parent_id")
                .map_err(unavailable)?
                != parent_id
            || payment
                .try_get::<&str, _>("provider_account_ref")
                .map_err(unavailable)?
                != o.provider_account_ref
            || payment
                .try_get::<&str, _>("business_intent_ref")
                .map_err(unavailable)?
                != o.business_intent_ref
            || payment
                .try_get::<&str, _>("currency")
                .map_err(unavailable)?
                != o.currency.as_str()
        {
            return Ok(InboxEffect::Quarantined);
        }
        let payment_id: &str = payment.try_get("id").map_err(unavailable)?;
        let material = o.material_digest()?;
        let prior: Option<(String, String)> = sqlx::query_as(
            "SELECT material_digest,receipt_ref FROM billium_payment_revision WHERE payment_id=$1 AND revision=$2")
            .bind(payment_id).bind(o.operation_revision).fetch_optional(tx.conn()).await.map_err(unavailable)?;
        if let Some((digest, reference)) = prior {
            return Ok(if digest == material {
                InboxEffect::Applied(reference)
            } else {
                InboxEffect::Quarantined
            });
        }

        let applied: Option<i64> = payment.try_get("applied_revision").map_err(unavailable)?;
        let held: bool = payment.try_get("held").map_err(unavailable)?;
        let adjacent: Vec<(i64, String, i64, i64)> = sqlx::query_as(
            "(SELECT revision,state,captured_minor,refunded_minor FROM billium_payment_revision
               WHERE payment_id=$1 AND revision<$2 ORDER BY revision DESC LIMIT 1)
             UNION ALL
             (SELECT revision,state,captured_minor,refunded_minor FROM billium_payment_revision
               WHERE payment_id=$1 AND revision>$2 ORDER BY revision LIMIT 1)",
        )
        .bind(payment_id)
        .bind(o.operation_revision)
        .fetch_all(tx.conn())
        .await
        .map_err(unavailable)?;
        let neighbors: Vec<_> = adjacent
            .into_iter()
            .map(|(revision, state, captured, refunded)| PaymentRevision {
                revision,
                state,
                captured,
                refunded,
            })
            .collect();
        let decision = if intent.as_deref() == Some("closed_no_effect") {
            PaymentDecision::Hold(Some("closed_intent_effect"))
        } else {
            o.decide(applied, held, &neighbors)
        };
        let mode = decision.mode();
        let reason = match decision {
            PaymentDecision::Hold(reason) => reason,
            _ => None,
        };
        let reference = o.receipt_ref();
        sqlx::query("INSERT INTO billium_payment_revision (receipt_id,payment_id,revision,material_digest,receipt_ref,
                proof_digest,state,requested_minor,authorized_minor,captured_minor,refunded_minor,mode,hold_reason)
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)")
            .bind(cmd.as_str()).bind(payment_id).bind(o.operation_revision).bind(&material).bind(&reference).bind(&proof)
            .bind(&o.state).bind(o.requested.0.minor).bind(o.authorized_total.0.minor)
            .bind(o.captured_total.0.minor).bind(o.refunded_total.0.minor).bind(mode).bind(reason)
            .execute(tx.conn()).await.map_err(unavailable)?;
        if decision != PaymentDecision::Stale {
            sqlx::query(
                "UPDATE billium_observed_payment SET held=$2,
                applied_revision=CASE WHEN $2 THEN applied_revision ELSE $3 END WHERE id=$1",
            )
            .bind(payment_id)
            .bind(matches!(decision, PaymentDecision::Hold(_)))
            .bind(o.operation_revision)
            .execute(tx.conn())
            .await
            .map_err(unavailable)?;
        }
        let topic = match decision {
            PaymentDecision::Hold(Some(_)) => Some("discrepancy.recorded.v1"),
            PaymentDecision::Assign => Some("payment.outcome.v1"),
            _ => None,
        };
        if let Some(topic) = topic {
            let body = json!({"receipt_ref":reference,"payment_ref":o.operation_ref,"revision":o.operation_revision,
                "original_payment_ref":o.original_payment_ref,"source_authority":o.source_authority,
                "mode":mode,"currency":o.currency,"observed_at":o.observed_at,"captured_minor":o.captured_total.0.minor.to_string(),
                "refunded_minor":o.refunded_total.0.minor.to_string(),"material_digest":material,"reason":reason});
            tx.append_event(
                cmd,
                &OutboxEvent {
                    id: with_prefix(cmd, "evt")?,
                    topic: topic.into(),
                    occurred_at: o.recorded_at,
                    payload: JsonObject::encode(&body)?,
                },
            )
            .await?;
        }
        Ok(InboxEffect::Applied(reference))
    }
}
