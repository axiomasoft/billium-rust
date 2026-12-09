use std::{collections::HashMap, error::Error};

use billium_core::{ProblemCode, scan_json_strict};
use billium_documents::DocumentScope;
use billium_store_pg::FinancialContext;
use billium_wire::{Ed25519Signer, Ed25519Verifier, WIRE_SIGNATURE_HEADER, sign_json, verify_json};
use ed25519_dalek::VerifyingKey;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

const MAX_MESSAGE: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EndpointConfig {
    url: String,
    kid: String,
    public_key: String,
}

pub(super) struct Endpoint {
    url: Url,
    verifier: Ed25519Verifier,
}

impl EndpointConfig {
    pub(super) fn build(self) -> Result<Endpoint, Box<dyn Error>> {
        let url = Url::parse(&self.url)?;
        let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
        if !(url.scheme() == "https" || url.scheme() == "http" && local)
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || self.kid.is_empty()
            || !self.kid.bytes().all(|b| b.is_ascii_graphic() && b != b';')
        {
            return Err("invalid host SPI endpoint".into());
        }
        let key = VerifyingKey::from_bytes(&crate::key(&self.public_key)?)?;
        Ok(Endpoint {
            url,
            verifier: Ed25519Verifier::new(HashMap::from([(self.kid, key)])),
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Scope<'a> {
    tenant_ref: &'a str,
    installation_ref: &'a str,
    seller_ref: &'a str,
    environment: &'a str,
}

impl<'a> From<DocumentScope<'a>> for Scope<'a> {
    fn from(scope: DocumentScope<'a>) -> Self {
        Self {
            tenant_ref: scope.tenant,
            installation_ref: scope.installation,
            seller_ref: scope.seller,
            environment: scope.environment,
        }
    }
}

impl<'a> From<&'a FinancialContext> for Scope<'a> {
    fn from(context: &'a FinancialContext) -> Self {
        let (tenant, installation, seller, environment) = context.scope.parts();
        DocumentScope {
            tenant,
            installation,
            seller,
            environment,
        }
        .into()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Call<'a> {
    pub operation: &'static str,
    pub scope: Scope<'a>,
    pub binding: &'a str,
    pub namespace: Option<&'a str>,
    pub idempotency_key: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a, T> {
    schema: &'static str,
    nonce: String,
    expires_at: String,
    #[serde(flatten)]
    call: Call<'a>,
    input: T,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply<T> {
    schema: String,
    nonce: String,
    result: T,
}

pub(super) struct Transport {
    pub client: Client,
    pub signer: Ed25519Signer,
}

impl Transport {
    pub(super) async fn invoke<T: DeserializeOwned>(
        &self,
        endpoint: &Endpoint,
        call: Call<'_>,
        input: impl Serialize,
    ) -> Result<T, ProblemCode> {
        let unavailable = ProblemCode::LookupUnavailable;
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| unavailable)?;
        let expires_at = jiff::Timestamp::now()
            .checked_add(std::time::Duration::from_secs(30))
            .map_err(|_| unavailable)?;
        let request = Request {
            schema: "billium.host.spi.request.v1",
            nonce: hex::encode(nonce),
            expires_at: format!("{expires_at:.6}"),
            call,
            input,
        };
        let raw = serde_json::to_vec(&request).map_err(|_| unavailable)?;
        let body = scan_json_strict(&raw)
            .and_then(|doc| doc.canonical_bytes())
            .map_err(|_| unavailable)?;
        if body.len() > MAX_MESSAGE {
            return Err(ProblemCode::ValidationInvalid);
        }
        let signature = sign_json(&self.signer, &body).map_err(|_| unavailable)?;
        let mut request_builder = self
            .client
            .post(endpoint.url.clone())
            .header(WIRE_SIGNATURE_HEADER, signature)
            .header("Content-Type", "application/json");
        if let Some(key) = request.call.idempotency_key {
            request_builder = request_builder.header("Idempotency-Key", key);
        }
        let mut response = request_builder
            .body(body)
            .send()
            .await
            .map_err(|_| unavailable)?;
        if response.status() != reqwest::StatusCode::OK
            || response
                .headers()
                .get("Content-Type")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                != Some("application/json")
        {
            return Err(unavailable);
        }
        let mut signatures = response.headers().get_all(WIRE_SIGNATURE_HEADER).iter();
        let signature = signatures
            .next()
            .and_then(|value| value.to_str().ok())
            .filter(|_| signatures.next().is_none())
            .ok_or(unavailable)?
            .to_owned();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unavailable)? {
            if chunk.len() > MAX_MESSAGE - bytes.len() {
                return Err(unavailable);
            }
            bytes.extend_from_slice(&chunk);
        }
        let (_, document) =
            verify_json(&endpoint.verifier, &signature, &bytes).map_err(|_| unavailable)?;
        let reply: Reply<T> = document.decode().map_err(|_| unavailable)?;
        if reply.schema != "billium.host.spi.result.v1" || reply.nonce != request.nonce {
            return Err(unavailable);
        }
        Ok(reply.result)
    }
}
