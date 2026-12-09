//! Ledger-only server. Read a host-provisioned grant from BILLIUM_HOST_CONFIG
//! (file path), DATABASE_URL for billium_app and BILLIUM_SIGNING_SEED (hex).
#![forbid(unsafe_code)]
use billium_api::{LedgerHost, router};
use billium_core::UtcTimestamp;
use billium_platform::ObservationGrant;
use billium_store_pg::{
    AdoptedSession, BillingSchema, FinancialContext, ObservationContext, PgStore, TenantScope,
};
use billium_wire::{Ed25519Signer, Ed25519Verifier};
use ed25519_dalek::{SigningKey, VerifyingKey};
use serde::Deserialize;
use std::{collections::HashMap, env, error::Error, fs, net::SocketAddr};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HostConfig {
    listen: SocketAddr,
    accounting_tax_context: Option<billium_platform::JsonObject>,
    schema: String,
    tenant: String,
    installation: String,
    seller: String,
    environment: String,
    client_kid: String,
    client_key: String,
    server_kid: String,
    source: String,
    lineage: String,
    partition: String,
    owner_session_ref: String,
    deployment_generation: i64,
    attachment_generation: i64,
    authority_epoch: i64,
    epoch: i64,
    certificate: String,
    expires_at: UtcTimestamp,
}

fn key(hex: &str) -> Result<[u8; 32], hex::FromHexError> {
    let mut bytes = [0; 32];
    hex::decode_to_slice(hex, &mut bytes)?;
    Ok(bytes)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let config: HostConfig = serde_json::from_slice(&fs::read(env::var("BILLIUM_HOST_CONFIG")?)?)?;
    let scope = TenantScope::new(
        &config.tenant,
        &config.installation,
        &config.seller,
        &config.environment,
    )?;
    let session = AdoptedSession {
        scope: scope.clone(),
        owner_session_ref: config.owner_session_ref,
        deployment_generation: config.deployment_generation,
        attachment_generation: config.attachment_generation,
        authority_epoch: config.authority_epoch,
        epoch: config.epoch,
        certificate: config.certificate,
        expires_at: config.expires_at,
    };
    let grant = ObservationGrant {
        channel: "payment.observation".into(),
        source: config.source,
        lineage: config.lineage,
        partition: config.partition,
        origin: None,
    };
    grant.key()?;
    let client = VerifyingKey::from_bytes(&key(&config.client_key)?)?;
    let signer = SigningKey::from_bytes(&key(&env::var("BILLIUM_SIGNING_SEED")?)?);
    let pool = sqlx::PgPool::connect(&env::var("DATABASE_URL")?).await?;
    let mut store = PgStore::new(pool, BillingSchema::new(&config.schema)?);
    if let Some(tax) = config.accounting_tax_context {
        store = store.with_accounting_export(scope.clone(), tax)?;
    }
    let host = LedgerHost {
        store,
        context: ObservationContext {
            financial: FinancialContext {
                scope,
                session: Some(session),
            },
            grant,
        },
        verifier: Ed25519Verifier::new(HashMap::from([(config.client_kid, client)])),
        signer: Ed25519Signer::new(config.server_kid, signer),
    };
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    println!("{}", listener.local_addr()?);
    axum::serve(listener, router(host)).await?;
    Ok(())
}
