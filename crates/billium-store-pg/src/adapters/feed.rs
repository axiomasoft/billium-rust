mod bootstrap;
mod read;

use std::{num::NonZeroU32, sync::Arc};

use billium_core::{PrefixedUlid, ProblemCode};
use billium_platform::{
    FeedContract, FeedRef, FeedScope, FeedSelection, FeedSnapshotSource, JsonObject, OpenFeed,
    feed_selection_digest, issue_feed_cursor, plan_feed_sources, valid_reference,
};
use billium_ports::{CommandBus, PortFuture, WireSigner, WireVerifier};
use serde::{Serialize, de::DeserializeOwned};

use super::{query::problem, receipt::unavailable, retention::lock_outbox_floor};
use crate::{PgStore, TenantScope, TenantTx};

/// Production command and query entry point for the public outbox feed.
pub struct PgFeed {
    store: PgStore,
    signer: Arc<dyn WireSigner>,
    verifier: Arc<dyn WireVerifier>,
    catalog: &'static [FeedContract],
    lease_seconds: NonZeroU32,
    snapshots: Option<Arc<dyn FeedSnapshotSource<TenantTx>>>,
}

impl PgFeed {
    /// Compose the feed with the installed catalog and host-provisioned signing keys.
    pub fn new(
        store: PgStore,
        signer: Arc<dyn WireSigner>,
        verifier: Arc<dyn WireVerifier>,
        catalog: &'static [FeedContract],
        lease_seconds: NonZeroU32,
    ) -> Self {
        Self {
            store,
            signer,
            verifier,
            catalog,
            lease_seconds,
            snapshots: None,
        }
    }

    /// Install the module snapshot dispatcher. Missing snapshot readers fail closed.
    pub fn with_snapshot_source(mut self, source: Arc<dyn FeedSnapshotSource<TenantTx>>) -> Self {
        self.snapshots = Some(source);
        self
    }
}

impl CommandBus<OpenFeed> for PgFeed {
    type Context = TenantScope;
    type Receipt = FeedSelection;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a TenantScope,
        key: &'a str,
        mut command: OpenFeed,
    ) -> PortFuture<'a, FeedSelection> {
        Box::pin(async move {
            let mut tx = self.store.begin_write(ctx).await.map_err(problem)?;
            let scope = current_scope(&mut tx, ctx).await?;
            validate_command(key, &command.subscription_ref, "sub")?;
            command.filter.normalize()?;
            let selection_digest = feed_selection_digest(&scope, &command.filter)?;
            lock_outbox_floor(&mut tx).await?;
            let previous: Option<(String, String)> = sqlx::query_as(
                "SELECT selection_digest, selection FROM billium_feed_subscription WHERE command_key = $1",
            )
            .bind(key).fetch_optional(tx.conn()).await.map_err(unavailable)?;
            if let Some((digest, bytes)) = previous {
                if digest != selection_digest {
                    return Err(ProblemCode::IdempotencyConflict.into());
                }
                tx.commit().await.map_err(problem)?;
                return Ok(decode(&bytes)?);
            }

            let (sources, replay_only) = plan_feed_sources(&command.filter, self.catalog)?;
            let reference = FeedRef {
                subscription_ref: command.subscription_ref,
                selection_digest,
            };
            let cursor = issue_feed_cursor(
                self.signer.as_ref(),
                &ctx.tenant,
                &reference,
                Default::default(),
                None,
            )?;
            let selection = FeedSelection {
                reference,
                scope,
                filter: command.filter,
                cursor,
            };
            sqlx::query(
                "INSERT INTO billium_feed_subscription (id, command_key, selection_digest, selection, source_keys, replay_only)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(selection.reference.subscription_ref.as_str())
            .bind(key)
            .bind(&selection.reference.selection_digest)
            .bind(encode(&selection)?)
            .bind(sources)
            .bind(replay_only)
            .execute(tx.conn()).await.map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(selection)
        })
    }
}

async fn current_scope(tx: &mut TenantTx, ctx: &TenantScope) -> Result<FeedScope, ProblemCode> {
    let lineage = sqlx::query_scalar("SELECT incarnation::text FROM billium_installation_state")
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .ok_or(ProblemCode::RecoveryRequired)?;
    Ok(FeedScope {
        installation_ref: ctx.installation.clone(),
        seller_ref: ctx.seller.clone(),
        environment: ctx.environment.clone(),
        lineage,
        channel: "events".into(),
        source_authority: "billium".into(),
    })
}

async fn subscription(
    tx: &mut TenantTx,
    ctx: &TenantScope,
    reference: &FeedRef,
) -> Result<(FeedSelection, Vec<String>, bool), ProblemCode> {
    let (bytes, sources, replay_only): (String, Vec<String>, bool) = sqlx::query_as(
        "SELECT selection, source_keys, replay_only FROM billium_feed_subscription WHERE id = $1",
    )
    .bind(reference.subscription_ref.as_str())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .ok_or(ProblemCode::ReferenceUnknown)?;
    let selection: FeedSelection = decode(&bytes)?;
    if selection.reference != *reference || selection.scope != current_scope(tx, ctx).await? {
        return Err(ProblemCode::RecoveryRequired);
    }
    Ok((selection, sources, replay_only))
}

fn validate_command(key: &str, id: &PrefixedUlid, prefix: &str) -> Result<(), ProblemCode> {
    if !valid_reference(key) || id.prefix() != prefix {
        return Err(ProblemCode::ValidationInvalid);
    }
    Ok(())
}

fn encode(value: &impl Serialize) -> Result<String, ProblemCode> {
    let raw = serde_json::to_vec(value).map_err(|_| ProblemCode::LookupUnavailable)?;
    JsonObject::parse(&raw)?.canonical()
}

fn decode<T: DeserializeOwned>(bytes: &str) -> Result<T, ProblemCode> {
    serde_json::from_str(bytes).map_err(|_| ProblemCode::LookupUnavailable)
}
