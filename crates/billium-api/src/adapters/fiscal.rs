use super::{LedgerHost, Outcome, ledger_routes, request_id, seller};
use axum::{Extension, Router, routing::post};
use billium_core::{ProblemCode, UtcTimestamp};
use billium_execution::{ExecutionCommand, FiscalCommand, RunFiscal};
use billium_platform::ReceiptResult;
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{ExecutionContext, PgFiscal};
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) struct FiscalHost {
    service: PgFiscal,
    context: ExecutionContext,
}

/// Mount the signed fiscal entry points for an execution-owning embedded host.
/// Bind the namespace and policy/correction privilege to the verified principal.
pub fn router_with_fiscal(
    host: LedgerHost,
    service: PgFiscal,
    namespace: &str,
    manage: bool,
) -> Result<Router, ProblemCode> {
    let context = ExecutionContext::new(host.context.financial.clone(), namespace, manage)?;
    Ok(ledger_routes(super::HttpProfile::LedgerOnly)
        .route(
            "/billium/v1/sellers/{sellerRef}/fiscal-commands",
            post(seller),
        )
        .route("/billium/v1/sellers/{sellerRef}/fiscal-work", post(seller))
        .route("/billium/v1/sellers/{sellerRef}/fiscal-read", post(seller))
        .layer(Extension(Arc::new(FiscalHost { service, context })))
        .with_state(Arc::new(host)))
}

pub(super) async fn handle(
    host: &LedgerHost,
    fiscal: Option<&FiscalHost>,
    schema: &str,
    body: &Value,
) -> Outcome {
    let fiscal = fiscal.ok_or(ProblemCode::SchemaUnsupported)?;
    if schema == "execution.fiscal.read.v1" {
        let id = serde_json::from_value(body["intentId"].clone())
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        let result = fiscal
            .service
            .execute(&fiscal.context, id)
            .await?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        return Ok((200, host.envelope(schema, json!({"result":result}))?));
    }
    let key = body["idempotencyKey"]
        .as_str()
        .ok_or(ProblemCode::ValidationInvalid)?;
    let now = jiff::Timestamp::now();
    let at: UtcTimestamp = format!("{now:.6}")
        .parse()
        .map_err(|_| ProblemCode::LookupUnavailable)?;
    let id = request_id(now, "cmd")?;
    let receipt = if schema == "execution.fiscal.command.v1" {
        let input: FiscalCommand = serde_json::from_value(body["command"].clone())
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        fiscal
            .service
            .dispatch(&fiscal.context, key, ExecutionCommand { id, at, input })
            .await?
    } else {
        let input = serde_json::from_value(body["command"].clone())
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        fiscal
            .service
            .dispatch(
                &fiscal.context,
                key,
                RunFiscal {
                    command: ExecutionCommand { id, at, input },
                    outcome_id: request_id(now, "cmd")?,
                },
            )
            .await?
    };
    if let ReceiptResult::Refused(refused) = receipt.result {
        return Err(refused.problem.into());
    }
    Ok((
        200,
        host.envelope(
            "execution.fiscal.receipt.v1",
            json!({"receiptRef": receipt.id, "replayed":receipt.replayed, "result":receipt.result}),
        )?,
    ))
}
