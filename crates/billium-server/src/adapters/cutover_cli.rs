use crate::{adapters::cutover::CutoverBus, credential, key};
use billium_import::{CutoverScope, verify_cutover};
use billium_ports::CommandBus;
use billium_store_pg::{BillingSchema, PgStore, TenantScope};
use billium_wire::Ed25519Verifier;
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use std::{collections::HashMap, env, error::Error, fs, io::Read, path::Path, time::Duration};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlConfig {
    scope: CutoverScope,
    schema: String,
    source_kid: String,
    source_key: String,
    authority_kid: String,
    authority_key: String,
}

pub(crate) async fn run(packet: &Path) -> Result<(), Box<dyn Error>> {
    let settings =
        fs::read(env::var_os("BILLIUM_CUTOVER_CONFIG").ok_or("missing BILLIUM_CUTOVER_CONFIG")?)?;
    let config: ControlConfig = serde_json::from_slice(&settings)?;
    let source_key = VerifyingKey::from_bytes(&key(&config.source_key)?)?;
    let authority_key = VerifyingKey::from_bytes(&key(&config.authority_key)?)?;
    if source_key == authority_key || config.source_kid == config.authority_kid {
        return Err("source and deployment authority require independent keys".into());
    }
    let source = Ed25519Verifier::new(HashMap::from([(config.source_kid, source_key)]));
    let authority = Ed25519Verifier::new(HashMap::from([(config.authority_kid, authority_key)]));
    let mut raw = Vec::new();
    const MAX_PACKET: u64 = 65_536;
    fs::File::open(packet)?
        .take(MAX_PACKET + 1)
        .read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_PACKET {
        return Err("authority packet exceeds 64 KiB".into());
    }
    let evidence = verify_cutover(&raw, &config.scope, &source, &authority)?;
    let idempotency_key = evidence.plan_digest().to_owned();
    let scope = TenantScope::new(
        &config.scope.tenant,
        &config.scope.installation,
        &config.scope.seller,
        &config.scope.environment,
    )?;
    let schema = BillingSchema::new(&config.schema)?;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(2))
        .connect_lazy(&credential(
            "BILLIUM_CUTOVER_DATABASE_URL",
            "BILLIUM_CUTOVER_DATABASE_URL_FILE",
        )?)
        .map_err(|_| "invalid PostgreSQL control connection settings")?;
    let bus = CutoverBus(PgStore::new(pool, schema));
    let receipt = bus
        .dispatch(&scope, &idempotency_key, evidence)
        .await
        .map_err(|problem| problem.code())?;
    println!("{receipt}");
    Ok(())
}
