use super::{Outcome, request_id, sign_outcome, signature};
use axum::{
    Router,
    body::to_bytes,
    extract::{Path, Request, State},
    response::Response,
    routing::post,
};
use billium_core::{ProblemCode, UtcTimestamp};
use billium_import::{
    ApplyHistory, PreviewHistory, ReconcileHistory, ResumeHistory, SignedArchive,
};
use billium_platform::{CommandReceipt, JsonObject};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{PgHistory, TenantScope};
use billium_wire::{Ed25519Signer, Ed25519Verifier, verify_json};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

struct RecoveryHost {
    importer: PgHistory,
    scope: TenantScope,
    operator: Ed25519Verifier,
    signer: Ed25519Signer,
}

/// Mount the opt-in recovery endpoint for one operator and source-book grant.
pub fn history_router(
    importer: PgHistory,
    scope: TenantScope,
    operator: Ed25519Verifier,
    signer: Ed25519Signer,
) -> Router {
    Router::new()
        .route("/billium/v1/sellers/{sellerRef}/history", post(handle))
        .with_state(Arc::new(RecoveryHost {
            importer,
            scope,
            operator,
            signer,
        }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Envelope {
    schema: String,
    installation_ref: String,
    seller_ref: String,
    environment: String,
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Operation {
    Preview {
        archive: Source,
    },
    Apply {
        archive: Source,
        batch: ReconcileHistory,
    },
    Resume {
        batch: ReconcileHistory,
    },
    Reconcile {
        batch: ReconcileHistory,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    document: JsonObject,
    signature: String,
}

impl Source {
    fn signed(self) -> Result<SignedArchive, ProblemCode> {
        Ok(SignedArchive {
            bytes: self.document.canonical()?.into_bytes(),
            signature: self.signature,
        })
    }
}

async fn handle(
    State(host): State<Arc<RecoveryHost>>,
    Path(seller): Path<String>,
    req: Request,
) -> Response {
    sign_outcome(&host.signer, dispatch(&host, &seller, req).await)
}

async fn dispatch(host: &RecoveryHost, seller: &str, req: Request) -> Outcome {
    let sig = signature(&req)?.to_owned();
    let bytes = to_bytes(req.into_body(), 16 * 1024 * 1024)
        .await
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    let (_, doc) =
        verify_json(&host.operator, &sig, &bytes).map_err(|_| ProblemCode::AuthUnauthenticated)?;
    let input: Envelope = doc.decode().map_err(|_| ProblemCode::ValidationInvalid)?;
    let (_, installation, authorized, env) = host.scope.parts();
    if authorized != seller
        || input.seller_ref != seller
        || input.installation_ref != installation
        || input.environment != env
    {
        return Err(ProblemCode::AuthDenied.into());
    }
    if input.schema != "billium.history.operation.v1" {
        return Err(ProblemCode::SchemaUnsupported.into());
    }
    let scope = &host.scope;
    let importer = &host.importer;
    let now = jiff::Timestamp::now();
    let received_at: UtcTimestamp = format!("{now:.6}")
        .parse()
        .map_err(|_| ProblemCode::LookupUnavailable)?;
    let value = match input.operation {
        Operation::Preview { archive } => {
            let preview = importer
                .execute(scope, PreviewHistory(archive.signed()?))
                .await?;
            json!({"batchId":preview.batch_id,"archiveDigest":preview.digest,"snapshotRows":preview.rows.len(),"tailEntries":preview.tail.len()})
        }
        Operation::Apply { archive, batch } => receipt(
            importer
                .dispatch(
                    scope,
                    &batch.batch_id,
                    ApplyHistory {
                        id: request_id(now, "cmd")?,
                        received_at,
                        archive: archive.signed()?,
                        expected_digest: batch.archive_digest,
                    },
                )
                .await?,
        ),
        Operation::Resume { batch } => {
            let key = batch.batch_id.clone();
            receipt(
                importer
                    .dispatch(
                        scope,
                        &key,
                        ResumeHistory {
                            id: request_id(now, "cmd")?,
                            received_at,
                            batch,
                        },
                    )
                    .await?,
            )
        }
        Operation::Reconcile { batch } => json!(importer.execute(scope, batch).await?),
    };
    Ok((200, value))
}

fn receipt(receipt: CommandReceipt) -> Value {
    json!({"receiptId":receipt.id.as_str(),"replayed":receipt.replayed,"result":receipt.result})
}
