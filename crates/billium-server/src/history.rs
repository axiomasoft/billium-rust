use billium_store_pg::{PgHistory, PgStore, TenantScope};
use billium_wire::{Ed25519Signer, Ed25519Verifier};
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use std::{collections::HashMap, error::Error};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HistoryConfig {
    operator: PublicKey,
    source: PublicKey,
    source_installation: String,
    source_book: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicKey {
    kid: String,
    public_key: String,
}

impl PublicKey {
    fn verifier(self) -> Result<Ed25519Verifier, Box<dyn Error>> {
        let key = VerifyingKey::from_bytes(&super::key(&self.public_key)?)?;
        Ok(Ed25519Verifier::new(HashMap::from([(self.kid, key)])))
    }
}

impl HistoryConfig {
    pub(super) fn router(
        self,
        store: &PgStore,
        scope: &TenantScope,
        signer: Ed25519Signer,
    ) -> Result<axum::Router, Box<dyn Error>> {
        let importer = PgHistory::new(
            store.clone(),
            scope.clone(),
            self.source_installation,
            self.source_book,
            Box::new(self.source.verifier()?),
        )?;
        Ok(billium_api::history_router(
            importer,
            scope.clone(),
            self.operator.verifier()?,
            signer,
        ))
    }
}
