use billium_core::{ProblemCode, scan_json_strict};
use billium_platform::{CommandReceipt, JsonObject, OperationClass};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_rating::{
    PriceKey, PriceQuote, PriceVersion, PublishPrice, QuotePrice, ReadPrice, StrategyRegistry,
};

use super::{
    control_receipt::{prepare, record, with_prefix},
    financial_runner::admit_modules,
    module_lifecycle::module_barrier,
    publication::checked_destinations,
    query::problem,
    receipt::{claim, unavailable},
};
use crate::{PgStore, TenantScope, TenantTx};

const PUBLISH: &str = "rating.price_version.publish.v1";
const PUBLISHED: &str = "rating.price_version.published.v1";

/// Production pricing command and semantic queries over seller-scoped PostgreSQL.
pub struct PgPricing {
    pub(super) store: PgStore,
    pub(super) event_destinations: Vec<String>,
}

impl PgPricing {
    /// Bind an app-role store for price publication and quote lookup.
    pub fn new(store: PgStore) -> Self {
        Self {
            store,
            event_destinations: Vec::new(),
        }
    }

    /// Register destinations for the price publication event.
    pub fn with_event_destinations(
        mut self,
        destinations: Vec<String>,
    ) -> Result<Self, ProblemCode> {
        self.event_destinations = checked_destinations(destinations)?;
        Ok(self)
    }
}

impl CommandBus<PublishPrice> for PgPricing {
    type Context = TenantScope;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        scope: &'a TenantScope,
        key: &'a str,
        command: PublishPrice,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            let price = command.price;
            if price.seller_ref != scope.seller {
                return Err(ProblemCode::AuthDenied.into());
            }
            let (claimant, key) = prepare(command.id, &[&scope.installation], key, &price)?;
            let mut tx = self.store.begin_write(scope).await.map_err(problem)?;
            if let Some(receipt) = claim(&mut tx, PUBLISH, &key, &claimant).await? {
                tx.commit().await.map_err(problem)?;
                return Ok(receipt);
            }

            module_barrier(&mut tx, false).await?;
            admit_modules(&mut tx, &["platform", "rating"], OperationClass::NewIntent).await?;
            StrategyRegistry::validate(&price)?;

            let body = claimant.input().canonical()?;
            let inserted = sqlx::query(
                "INSERT INTO billium_rating_price_version (id,price_ref,version,receipt_id,body)
                 VALUES ($1,$2,$3,$4,$5)
                 ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,price_ref,version)
                 DO NOTHING",
            )
            .bind(with_prefix(claimant.id(), "rat")?.as_str())
            .bind(&price.key.price_ref)
            .bind(price.key.version.get())
            .bind(claimant.id().as_str())
            .bind(&body)
            .execute(tx.conn())
            .await
            .map_err(unavailable)?
            .rows_affected()
                == 1;
            if !inserted && load_body(&mut tx, &price.key).await?.as_deref() != Some(&body) {
                return Err(ProblemCode::IdempotencyConflict.into());
            }

            tx.event_destinations.clone_from(&self.event_destinations);
            let receipt = record(
                &mut tx,
                &claimant,
                "rating.price_version_published",
                JsonObject::encode(&serde_json::json!({
                    "priceRef": price.key.price_ref,
                    "version": price.key.version,
                    "priceDigest": claimant.digest(),
                }))?,
                inserted.then_some((PUBLISHED, command.received_at)),
            )
            .await?;
            tx.commit().await.map_err(problem)?;
            Ok(receipt)
        })
    }
}

async fn load_body(tx: &mut TenantTx, key: &PriceKey) -> Result<Option<String>, ProblemCode> {
    sqlx::query_scalar(
        "SELECT body FROM billium_rating_price_version WHERE price_ref=$1 AND version=$2",
    )
    .bind(&key.price_ref)
    .bind(key.version.get())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)
}

pub(super) async fn load_price(
    tx: &mut TenantTx,
    key: &PriceKey,
) -> Result<Option<PriceVersion>, ProblemCode> {
    load_body(tx, key)
        .await?
        .map(|body| {
            scan_json_strict(body.as_bytes())
                .and_then(|document| document.decode().map_err(Into::into))
                .map_err(|_| ProblemCode::LookupUnavailable)
        })
        .transpose()
}

impl SemanticQuery<ReadPrice> for PgPricing {
    type Context = TenantScope;
    type Output = Option<PriceVersion>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        query: ReadPrice,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let price = load_price(&mut tx, &query.key).await?;
            tx.commit().await.map_err(problem)?;
            Ok(price)
        })
    }
}

impl SemanticQuery<QuotePrice> for PgPricing {
    type Context = TenantScope;
    type Output = Option<PriceQuote>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        query: QuotePrice,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let price = self.execute(scope, ReadPrice { key: query.key }).await?;
            Ok(price
                .map(|price| StrategyRegistry::quote(&price, &query.input))
                .transpose()?)
        })
    }
}
