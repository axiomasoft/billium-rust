use std::collections::BTreeMap;

use billium_core::ProblemCode;
use billium_platform::{
    AcknowledgeBootstrap, BootstrapFeed, FeedBootstrap, FeedPosition, issue_feed_cursor,
};
use billium_ports::{CommandBus, PortFuture};

use super::{PgFeed, decode, encode, subscription, validate_command};
use crate::adapters::{
    query::problem,
    receipt::unavailable,
    retention::{lock_outbox_floor, position},
};
use crate::{TenantScope, TenantTx};

impl CommandBus<BootstrapFeed> for PgFeed {
    type Context = TenantScope;
    type Receipt = FeedBootstrap;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a TenantScope,
        key: &'a str,
        command: BootstrapFeed,
    ) -> PortFuture<'a, FeedBootstrap> {
        Box::pin(async move {
            let mut tx = self.store.begin_feed_snapshot(ctx).await.map_err(problem)?;
            let (selection, sources, replay_only) =
                subscription(&mut tx, ctx, &command.reference).await?;
            validate_command(key, &command.lease_ref, "lse")?;
            if command.snapshot_ref.prefix() != "snp" {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let floor = lock_outbox_floor(&mut tx).await?;
            let previous: Option<(String, bool)> = sqlx::query_as(
                "SELECT bootstrap, acknowledged_at IS NOT NULL OR expires_at > clock_timestamp()
                 FROM billium_feed_bootstrap_lease WHERE command_key = $1",
            )
            .bind(key)
            .fetch_optional(tx.conn())
            .await
            .map_err(unavailable)?;
            if let Some((bytes, active)) = previous {
                let bootstrap: FeedBootstrap = decode(&bytes)?;
                if bootstrap.reference != command.reference {
                    return Err(ProblemCode::IdempotencyConflict.into());
                }
                if !active || bootstrap.cursor.position < floor {
                    return Err(ProblemCode::RecoveryRequired.into());
                }
                tx.commit().await.map_err(problem)?;
                return Ok(bootstrap);
            }

            let base = if replay_only {
                if floor != FeedPosition::default() {
                    return Err(ProblemCode::RecoveryRequired.into());
                }
                floor
            } else {
                // Both the horizon and all module reads see the same MVCC snapshot.
                latest_safe_position(&mut tx).await?.unwrap_or(floor)
            };
            let expires: String = sqlx::query_scalar(
                "SELECT to_char((transaction_timestamp() + make_interval(secs => $1::bigint))
                     AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
            )
            .bind(i64::from(self.lease_seconds.get()))
            .fetch_one(tx.conn())
            .await
            .map_err(unavailable)?;
            let mut snapshots = BTreeMap::new();
            for key in sources {
                let reader = self
                    .snapshots
                    .as_ref()
                    .ok_or(ProblemCode::RecoveryRequired)?;
                snapshots.insert(
                    key.clone(),
                    reader.snapshot(&mut tx, &key, &selection).await?,
                );
            }
            let cursor = issue_feed_cursor(
                self.signer.as_ref(),
                &ctx.tenant,
                &command.reference,
                base,
                Some(command.lease_ref.clone()),
            )?;
            let mut bootstrap = FeedBootstrap {
                reference: command.reference,
                lease_ref: command.lease_ref,
                snapshot_ref: command.snapshot_ref,
                snapshot_digest: String::new(),
                snapshots,
                cursor,
                expires_at: expires
                    .parse()
                    .map_err(|_| ProblemCode::LookupUnavailable)?,
            };
            bootstrap.snapshot_digest = bootstrap.digest()?;
            save(&mut tx, key, &bootstrap).await?;
            tx.commit().await.map_err(problem)?;
            Ok(bootstrap)
        })
    }
}

async fn latest_safe_position(tx: &mut TenantTx) -> Result<Option<FeedPosition>, ProblemCode> {
    sqlx::query_as(
        "SELECT tx_id::text, ordinal FROM billium_outbox_event
         WHERE tx_id < pg_snapshot_xmin(pg_current_snapshot()) ORDER BY tx_id DESC, ordinal DESC LIMIT 1",
    )
    .fetch_optional(tx.conn()).await.map_err(unavailable)?.map(position).transpose()
}

async fn save(tx: &mut TenantTx, key: &str, bootstrap: &FeedBootstrap) -> Result<(), ProblemCode> {
    let base = bootstrap.cursor.position;
    let inserted = sqlx::query(
        "INSERT INTO billium_feed_bootstrap_lease
          (id, subscription_id, command_key, base_tx_id, base_ordinal, snapshot_digest, bootstrap, expires_at)
         SELECT $1, $2, $3, $4::text::xid8, $5, $6, $7, $8::text::timestamptz
         WHERE $8::text::timestamptz > clock_timestamp()",
    )
    .bind(bootstrap.lease_ref.as_str())
    .bind(bootstrap.reference.subscription_ref.as_str())
    .bind(key)
    .bind(base.tx_id.to_string())
    .bind(base.ordinal)
    .bind(&bootstrap.snapshot_digest)
    .bind(encode(bootstrap)?)
    .bind(bootstrap.expires_at.to_string())
    .execute(tx.conn()).await.map_err(unavailable)?;
    if inserted.rows_affected() != 1 {
        return Err(ProblemCode::RecoveryRequired);
    }
    Ok(())
}

impl CommandBus<AcknowledgeBootstrap> for PgFeed {
    type Context = TenantScope;
    type Receipt = ();

    fn dispatch<'a>(
        &'a self,
        ctx: &'a TenantScope,
        key: &'a str,
        command: AcknowledgeBootstrap,
    ) -> PortFuture<'a, ()> {
        Box::pin(async move {
            let mut tx = self.store.begin_write(ctx).await.map_err(problem)?;
            subscription(&mut tx, ctx, &command.reference).await?;
            validate_command(key, &command.lease_ref, "lse")?;
            let floor = lock_outbox_floor(&mut tx).await?;
            let (digest, xid, ordinal, acknowledged, active): (String, String, i64, bool, bool) =
                sqlx::query_as(
                    "SELECT snapshot_digest, base_tx_id::text, base_ordinal,
                        acknowledged_at IS NOT NULL, expires_at > clock_timestamp()
                     FROM billium_feed_bootstrap_lease WHERE id = $1 AND subscription_id = $2",
                )
                .bind(command.lease_ref.as_str())
                .bind(command.reference.subscription_ref.as_str())
                .fetch_optional(tx.conn())
                .await
                .map_err(unavailable)?
                .ok_or(ProblemCode::RecoveryRequired)?;
            if !acknowledged && (!active || position((xid, ordinal))? < floor) {
                return Err(ProblemCode::RecoveryRequired.into());
            }
            if digest != command.snapshot_digest {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            if !acknowledged {
                sqlx::query("UPDATE billium_feed_bootstrap_lease SET acknowledged_at = statement_timestamp() WHERE id = $1")
                    .bind(command.lease_ref.as_str()).execute(tx.conn()).await.map_err(unavailable)?;
            }
            tx.commit().await.map_err(problem)?;
            Ok(())
        })
    }
}
