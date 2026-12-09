use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::{FeedEvent, FeedPage, ReadFeed, issue_feed_cursor, verify_feed_cursor};
use billium_ports::{PortFuture, SemanticQuery};

use super::{PgFeed, subscription};
use crate::TenantScope;
use crate::adapters::{
    query::problem,
    receipt::unavailable,
    retention::{outbox_floor, position},
};

type EventRow = (String, i64, String, String, String, String);

impl SemanticQuery<ReadFeed> for PgFeed {
    type Context = TenantScope;
    type Output = FeedPage;

    fn execute<'a>(&'a self, ctx: &'a TenantScope, query: ReadFeed) -> PortFuture<'a, FeedPage> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(ctx).await.map_err(problem)?;
            let (selection, _, _) = subscription(&mut tx, ctx, &query.reference).await?;
            if !(1..=1000).contains(&query.limit) {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let (mut scanned, lease) = match &query.cursor {
                Some(token) => verify_feed_cursor(
                    self.verifier.as_ref(),
                    &ctx.tenant,
                    &query.reference,
                    token,
                )?,
                None => (selection.cursor.position, None),
            };
            if let Some(lease) = &lease {
                let active: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT FROM billium_feed_bootstrap_lease
                     WHERE id = $1 AND subscription_id = $2
                       AND (acknowledged_at IS NOT NULL OR expires_at > transaction_timestamp()))",
                )
                .bind(lease.as_str())
                .bind(query.reference.subscription_ref.as_str())
                .fetch_one(tx.conn())
                .await
                .map_err(unavailable)?;
                if !active {
                    return Err(ProblemCode::RecoveryRequired.into());
                }
            }
            let retained_floor = outbox_floor(&mut tx).await?;
            if scanned < retained_floor {
                return Err(ProblemCode::RecoveryRequired.into());
            }

            let rows: Vec<EventRow> = sqlx::query_as(
                "SELECT tx_id::text, ordinal, id, type, payload,
                    to_char(occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
                 FROM billium_outbox_event
                 WHERE (tx_id, ordinal) > ($1::text::xid8, $2)
                   AND tx_id < pg_snapshot_xmin(pg_current_snapshot())
                 ORDER BY tx_id, ordinal LIMIT $3",
            )
            .bind(scanned.tx_id.to_string())
            .bind(scanned.ordinal)
            .bind(i64::from(query.limit) + 1)
            .fetch_all(tx.conn())
            .await
            .map_err(unavailable)?;
            let limit = usize::from(query.limit);
            let has_more = rows.len() > limit;
            let mut events = Vec::new();
            for (xid, ordinal, id, event_type, payload, occurred_at) in rows.into_iter().take(limit)
            {
                scanned = position((xid, ordinal))?;
                if selection
                    .filter
                    .event_types
                    .binary_search(&event_type)
                    .is_ok()
                {
                    events.push(FeedEvent {
                        id: PrefixedUlid::parse_with_prefix("evt", &id)
                            .map_err(|_| ProblemCode::LookupUnavailable)?,
                        event_type,
                        payload,
                        occurred_at: occurred_at
                            .parse::<UtcTimestamp>()
                            .map_err(|_| ProblemCode::LookupUnavailable)?,
                    });
                }
            }
            let next_cursor = issue_feed_cursor(
                self.signer.as_ref(),
                &ctx.tenant,
                &query.reference,
                scanned,
                lease,
            )?;
            tx.commit().await.map_err(problem)?;
            Ok(FeedPage {
                reference: query.reference,
                events,
                next_cursor,
                has_more,
                retained_floor,
            })
        })
    }
}
