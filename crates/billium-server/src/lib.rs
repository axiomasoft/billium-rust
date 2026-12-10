//! Manifest-driven billing HTTP server. Read a host-provisioned grant from BILLIUM_HOST_CONFIG
//! (file path), DATABASE_URL for billium_app and BILLIUM_SIGNING_SEED (hex).
//! Optional `accounting_subscriber` provisions a stable `subscriber`, `kid` and hex
//! `public_key` for pull, ack and file export. Set `wakeup_url` for push hints and
//! `wakeup_ca_pem` to the trusted CA certificate for an HTTPS consumer.
#![forbid(unsafe_code)]
mod accounting;
mod adapters;
mod application;
#[path = "adapters/cutover_cli.rs"]
mod cutover_cli;
mod history;
use adapters::lifecycle::{self, Readiness};
use application::Composition;
#[path = "adapters/host_spi/mod.rs"]
mod host_spi;
use billium_api::{
    AccountingSubscriber, HOST_OPERATIONS_OPENAPI, HostOperations, HttpProfile, LEGACY_OPENAPI,
    LedgerHost, accounting_router, ledger_bindings, router_with_host_spi,
    router_with_remote_operations,
};
use billium_core::UtcTimestamp;
use billium_platform::ObservationGrant;
use billium_store_pg::{
    AdoptedSession, BillingSchema, FinancialContext, ObservationContext, PgStore, TenantScope,
};
use billium_wire::{Ed25519Signer, Ed25519Verifier};
use ed25519_dalek::{SigningKey, VerifyingKey};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;
use std::{collections::HashMap, env, error::Error, fs, net::SocketAddr};
use tokio::{sync::watch, task::JoinSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HostConfig {
    listen: SocketAddr,
    #[serde(default)]
    profile: HttpProfile,
    history_import: Option<history::HistoryConfig>,
    #[serde(default)]
    host_operations: HostOperations,
    #[serde(default)]
    host_spi: host_spi::SpiConfig,
    accounting_subscriber: Option<accounting::ExportConfig>,
    accounting_tax_context: Option<billium_platform::JsonObject>,
    #[serde(default)]
    outgoing_payments: bool,
    otlp_metrics: Option<OtlpConfig>,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OtlpConfig {
    endpoint: String,
    ca_pem: Option<PathBuf>,
}

fn credential(name: &str, file_var: &str) -> Result<String, Box<dyn Error>> {
    if let Some(path) = env::var_os(file_var) {
        if env::var_os(name).is_some() {
            return Err(format!("set either {name} or {file_var}").into());
        }
        return Ok(fs::read_to_string(path)?
            .trim_end_matches(['\r', '\n'])
            .to_owned());
    }
    Ok(env::var(name)?)
}

fn key(hex: &str) -> Result<[u8; 32], hex::FromHexError> {
    let mut bytes = [0; 32];
    hex::decode_to_slice(hex, &mut bytes)?;
    Ok(bytes)
}

// FromHexError::InvalidHexCharacter echoes the offending character and its
// position. main prints the error, so a typo would put part of the seed in logs.
fn signing_seed(hex: &str) -> Result<SigningKey, &'static str> {
    key(hex)
        .map(|seed| SigningKey::from_bytes(&seed))
        .map_err(|_| "BILLIUM_SIGNING_SEED must be 64 hex characters")
}

/// Run the production server or one of its configuration and contract commands.
pub async fn run() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let argument = args.next();
    match argument.as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("--authority-cutover") => {
            let packet = args.next().ok_or("expected an authority packet path")?;
            if args.next().is_some() {
                return Err("expected exactly one authority packet path".into());
            }
            return cutover_cli::run(packet.as_ref()).await;
        }
        Some("--openapi") => {
            print!("{LEGACY_OPENAPI}");
            return Ok(());
        }
        Some("--host-openapi") => {
            print!("{HOST_OPERATIONS_OPENAPI}");
            return Ok(());
        }
        _ => {}
    }
    let config: HostConfig = serde_json::from_slice(&fs::read(env::var("BILLIUM_HOST_CONFIG")?)?)?;
    let composition = Composition::from_config(&config)?;
    #[cfg(feature = "remote")]
    let optional_workers = adapters::workers::prepare(&config)?;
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
    let schema = BillingSchema::new(&config.schema)?;
    if argument.as_deref() == Some(std::ffi::OsStr::new("--check-config")) {
        println!("{}", serde_json::to_string(&composition)?);
        return Ok(());
    }
    let signer = signing_seed(&credential(
        "BILLIUM_SIGNING_SEED",
        "BILLIUM_SIGNING_SEED_FILE",
    )?)?;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(Duration::from_secs(2))
        .connect_lazy(&credential("DATABASE_URL", "BILLIUM_DATABASE_URL_FILE")?)
        .map_err(|_| "invalid PostgreSQL runtime connection settings")?;
    let mut store = PgStore::new(pool.clone(), schema);
    #[cfg(feature = "remote")]
    let accounting_projection = config.accounting_tax_context.is_some();
    if let Some(tax) = config.accounting_tax_context {
        store = store.with_accounting_export(scope.clone(), tax)?;
    }
    let mut export = axum::Router::new();
    #[cfg(feature = "remote")]
    let mut wakeup_subscriber = None;
    if let Some(settings) = config.accounting_subscriber {
        let verifier = Ed25519Verifier::new(HashMap::from([(
            settings.kid,
            VerifyingKey::from_bytes(&key(&settings.public_key)?)?,
        )]));
        let subscriber = Arc::new(AccountingSubscriber::new(
            store.clone(),
            scope.clone(),
            settings.subscriber,
            verifier,
            Ed25519Signer::new(config.server_kid.clone(), signer.clone()),
        )?);
        #[cfg(feature = "remote")]
        if composition.accounting_wakeup {
            wakeup_subscriber = Some(subscriber.clone());
        }
        export = accounting_router(subscriber);
    }
    if let Some(settings) = config.history_import {
        export = export.merge(settings.router(
            &store,
            &scope,
            Ed25519Signer::new(config.server_kid.clone(), signer.clone()),
        )?);
    }
    let context = ObservationContext {
        financial: FinancialContext {
            scope,
            session: Some(session),
        },
        grant,
    };
    let (drain, stop) = watch::channel(false);
    let readiness = Readiness {
        store: store.clone(),
        context: context.financial.clone(),
        composition,
        drain: stop,
        wakeup_healthy: Arc::new(AtomicBool::new(false)),
    };
    #[cfg(feature = "remote")]
    let metrics_context = ObservationContext {
        financial: context.financial.clone(),
        grant: context.grant.clone(),
    };
    let spi = config.host_spi.build(
        &store,
        &context.financial,
        Ed25519Signer::new(config.server_kid.clone(), signer.clone()),
    )?;
    let host = LedgerHost {
        store,
        context,
        verifier: Ed25519Verifier::new(HashMap::from([(config.client_kid, client)])),
        signer: Ed25519Signer::new(config.server_kid, signer),
    };
    let app = if readiness.composition.remote() {
        router_with_remote_operations(host, config.host_operations)?
    } else {
        let bindings = ledger_bindings(host.store.clone())?;
        router_with_host_spi(host, config.profile, bindings, config.host_operations, spi)?
    };
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    let workers = JoinSet::new();
    #[cfg(feature = "remote")]
    let workers = optional_workers.start(
        workers,
        readiness.clone(),
        wakeup_subscriber,
        metrics_context,
        accounting_projection,
    );
    lifecycle::serve(
        listener,
        lifecycle::routes(app.merge(export), readiness),
        pool,
        drain,
        workers,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::signing_seed;

    #[test]
    fn malformed_signing_seed_error_does_not_echo_secret_material() {
        let seed = format!("{}q{}", "ab".repeat(16), "cd".repeat(15));
        let error = signing_seed(&seed).err().unwrap_or_default();
        assert!(!error.is_empty());
        assert!(!error.contains('q') && !error.contains("32"));
        assert!(signing_seed(&"0f".repeat(32)).is_ok());
    }
}
