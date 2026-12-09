use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::{
    Delivery, DeliveryCommand, DeliveryResult, EventPublisher, valid_reference,
};
use billium_ports::{CommandBus, PortFuture};
use sqlx::Row;

use super::{query::problem, receipt::unavailable};
use crate::{PgStore, TenantScope};

/// Scoped relay for one host-configured destination, shared by both lanes.
pub struct PgRelay {
    store: PgStore,
    destination: String,
    lease_seconds: i32,
    backoff_seconds: i32,
    budget: i32,
}

/// Outcomes from one pass of the relay.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RelayReport {
    /// Number of deliveries leased to this pass.
    pub claimed: usize,
    /// Number acknowledged by the destination and persisted.
    pub delivered: usize,
    /// Number of failed sends whose outcome was persisted.
    pub failed: usize,
    /// Number whose lease changed before the outcome was saved.
    pub stale: usize,
}

impl PgRelay {
    /// Set explicit lease, backoff and consecutive-failure budget for the destination.
    pub fn new(
        store: PgStore,
        destination: String,
        lease_seconds: i32,
        backoff_seconds: i32,
        budget: i32,
    ) -> Result<Self, ProblemCode> {
        if !valid_reference(&destination) || lease_seconds < 1 || backoff_seconds < 1 || budget < 1
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(Self {
            store,
            destination,
            lease_seconds,
            backoff_seconds,
            budget,
        })
    }

    /// Claim, send outside the database transaction and persist outcomes using
    /// the original fenced lease. Supply a fresh token for each polling pass.
    pub async fn relay(
        &self,
        scope: &TenantScope,
        token: &PrefixedUlid,
        lane: billium_platform::DeliveryLane,
        limit: u16,
        clock: impl Fn() -> UtcTimestamp,
        publisher: &impl EventPublisher,
    ) -> Result<RelayReport, Box<billium_core::ProblemDetails>> {
        let DeliveryResult::Claimed(claims) = self
            .dispatch(
                scope,
                token.as_str(),
                DeliveryCommand::Claim {
                    lane,
                    now: clock(),
                    limit,
                },
            )
            .await?
        else {
            return Err(Box::new(ProblemCode::LookupUnavailable.into()));
        };
        let mut report = RelayReport {
            claimed: claims.len(),
            ..RelayReport::default()
        };
        for claim in claims {
            let delivered = publisher.publish(&self.destination, &claim).await.is_ok();
            let result = self
                .dispatch(
                    scope,
                    token.as_str(),
                    DeliveryCommand::Finish {
                        id: claim.id,
                        attempt: claim.attempt,
                        now: clock(),
                        delivered,
                    },
                )
                .await?;
            match result {
                DeliveryResult::Changed(true) if delivered => report.delivered += 1,
                DeliveryResult::Changed(true) => report.failed += 1,
                _ => report.stale += 1,
            }
        }
        Ok(report)
    }
}

impl CommandBus<DeliveryCommand> for PgRelay {
    type Context = TenantScope;
    type Receipt = DeliveryResult;

    fn dispatch<'a>(
        &'a self,
        scope: &'a TenantScope,
        key: &'a str,
        command: DeliveryCommand,
    ) -> PortFuture<'a, DeliveryResult> {
        Box::pin(async move {
            let token = PrefixedUlid::parse_with_prefix("lse", key)
                .map_err(|_| ProblemCode::ValidationInvalid)?;
            let mut tx = self.store.begin_write(scope).await.map_err(problem)?;
            let conn = tx.conn();
            let result = match command {
                DeliveryCommand::Claim { lane, now, limit } => {
                    if !(1..=1000).contains(&limit) {
                        return Err(ProblemCode::ValidationInvalid.into());
                    }
                    let rows = sqlx::query(CLAIM)
                        .bind(&self.destination)
                        .bind(lane.prefix())
                        .bind(now.to_string())
                        .bind(i64::from(limit))
                        .bind(self.lease_seconds)
                        .bind(self.budget)
                        .bind(token.as_str())
                        .fetch_all(conn)
                        .await
                        .map_err(unavailable)?;
                    let claims = rows
                        .into_iter()
                        .map(|row| {
                            let stamp: Option<&str> =
                                row.try_get("occurred").map_err(unavailable)?;
                            Ok(Delivery {
                                id: PrefixedUlid::parse(
                                    row.try_get("message_id").map_err(unavailable)?,
                                )
                                .map_err(|_| ProblemCode::LookupUnavailable)?,
                                attempt: row.try_get("attempts").map_err(unavailable)?,
                                event_type: row.try_get("type").map_err(unavailable)?,
                                occurred_at: stamp
                                    .map(UtcTimestamp::parse)
                                    .transpose()
                                    .map_err(|_| ProblemCode::LookupUnavailable)?,
                                bytes: row.try_get("bytes").map_err(unavailable)?,
                            })
                        })
                        .collect::<Result<Vec<_>, ProblemCode>>()?;
                    DeliveryResult::Claimed(claims)
                }
                DeliveryCommand::Finish {
                    id,
                    attempt,
                    now,
                    delivered,
                } => {
                    let rows = sqlx::query(FINISH)
                        .bind(&self.destination)
                        .bind(id.as_str())
                        .bind(token.as_str())
                        .bind(attempt)
                        .bind(now.to_string())
                        .bind(delivered)
                        .bind(self.budget)
                        .bind(self.backoff_seconds)
                        .execute(conn)
                        .await
                        .map_err(unavailable)?;
                    DeliveryResult::Changed(rows.rows_affected() == 1)
                }
                DeliveryCommand::Requeue { id, now } => {
                    let rows = sqlx::query(
                        "UPDATE billium_outbox_delivery SET status = 'pending', available_at = $3::text::timestamptz,
                            consecutive_failures = 0, last_error_class = NULL
                         WHERE destination_ref = $1 AND message_id = $2 AND status = 'parked'",
                    ).bind(&self.destination).bind(id.as_str()).bind(now.to_string())
                        .execute(conn).await.map_err(unavailable)?;
                    DeliveryResult::Changed(rows.rows_affected() == 1)
                }
            };
            tx.commit().await.map_err(problem)?;
            Ok(result)
        })
    }
}

const CLAIM: &str = "
    WITH due AS (
        SELECT message_id, (status = 'in_flight')::int AS expiry
        FROM billium_outbox_delivery
        WHERE destination_ref = $1 AND lane = $2 AND status IN ('pending', 'in_flight')
          AND available_at <= $3::text::timestamptz
          AND (status = 'pending' OR claim_until <= $3::text::timestamptz)
        ORDER BY available_at, message_id LIMIT $4 FOR UPDATE SKIP LOCKED
    ), claims AS (
        UPDATE billium_outbox_delivery d
        SET status = CASE WHEN consecutive_failures + expiry >= $6 THEN 'parked' ELSE 'in_flight' END,
            claim_token = CASE WHEN consecutive_failures + expiry < $6 THEN $7 END,
            claim_until = CASE WHEN consecutive_failures + expiry < $6
                THEN $3::text::timestamptz + $5::integer * interval '1 second' END,
            attempts = attempts + 1, consecutive_failures = consecutive_failures + expiry,
            last_error_class = CASE WHEN expiry = 1 THEN 'claim_expired' ELSE last_error_class END
        FROM due WHERE d.message_id = due.message_id AND d.destination_ref = $1
        RETURNING d.message_id, d.event_id, d.command_id, d.attempts, d.status, d.available_at
    )
    SELECT claims.message_id, attempts, e.type,
        to_char(e.occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS occurred,
        coalesce(e.payload, c.envelope) AS bytes
    FROM claims LEFT JOIN billium_outbox_event e ON e.id = claims.event_id
                LEFT JOIN billium_outbox_command c ON c.id = claims.command_id
    WHERE claims.status = 'in_flight'
    ORDER BY claims.available_at, claims.message_id";

const FINISH: &str = "
    UPDATE billium_outbox_delivery
    SET status = CASE WHEN $6 THEN 'delivered'
                      WHEN consecutive_failures + 1 >= $7 THEN 'parked' ELSE 'pending' END,
        claim_token = NULL, claim_until = NULL,
        delivered_at = CASE WHEN $6 THEN $5::text::timestamptz END,
        consecutive_failures = CASE WHEN $6 THEN 0 ELSE consecutive_failures + 1 END,
        last_error_class = CASE WHEN NOT $6 THEN 'publication_failed' END,
        available_at = CASE WHEN $6 THEN available_at ELSE $5::text::timestamptz
            + ($8::bigint << least(consecutive_failures, 6)) * interval '1 second' END
    WHERE destination_ref = $1 AND message_id = $2 AND status = 'in_flight'
      AND claim_token = $3 AND attempts = $4";
