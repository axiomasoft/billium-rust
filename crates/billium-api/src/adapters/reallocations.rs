use billium_core::{ProblemCode, ProblemDetails, UtcTimestamp};
use billium_platform::{FinancialCommand, JsonObject, ReceiptResult};
use billium_ports::CommandBus;
use billium_store_pg::{LegacyReallocation, PgFinancialRunner, PgStore};
use serde_json::{Value, json};

use super::{LegacyBindings, LegacyResponse, request_id};
use crate::application::digest;

/// Bind the optional legacy ledger mutation to PostgreSQL's financial runner.
pub fn ledger_bindings(store: PgStore) -> Result<LegacyBindings, ProblemCode> {
    let mut bindings = LegacyBindings::default();
    bindings.bind(
        "billium.server.ledger.reallocate",
        move |context, request| {
            let store = store.clone();
            Box::pin(async move {
                let key = request.command_key.ok_or(ProblemCode::ValidationInvalid)?;
                let now = jiff::Timestamp::now();
                let at: UtcTimestamp = format!("{now:.6}")
                    .parse()
                    .map_err(|_| ProblemCode::LookupUnavailable)?;
                let runner = PgFinancialRunner::new(
                    store,
                    LegacyReallocation::new(context.grant.source.clone(), at),
                )
                .with_event_destinations(vec!["feed".into()])?;
                let mut input: serde_json::Map<String, Value> = request.body.decode()?;
                // The caller's source is part of the persisted digest. A different
                // source cannot replay this seller's result using the same body and key.
                input.remove("digest");
                input.insert("sourceAuthority".into(), json!(context.grant.source));
                let command = FinancialCommand::new(
                    request_id(now, "cmd")?,
                    JsonObject::encode(&input)?.canonical()?.as_bytes(),
                )?;
                let receipt = runner.dispatch(&context.financial, &key, command).await?;
                let body = match receipt.result {
                    ReceiptResult::Accepted { body, .. } => body,
                    ReceiptResult::Refused(refused) => {
                        return Err(ProblemDetails::from(refused.problem));
                    }
                };
                let decoded: Value = body.decode()?;
                let reference = decoded["receipt_ref"]
                    .as_str()
                    .ok_or(ProblemCode::LookupUnavailable)?;
                let (_, installation, seller, environment) = context.financial.scope.parts();
                Ok(LegacyResponse::Ok(JsonObject::encode(&digest(json!({
                    "schema": "ledger.allocation_receipt.v1",
                    "installationRef": installation,
                    "sellerRef": seller,
                    "environment": environment,
                    "receiptRef": reference,
                    "kind": "reallocation",
                    "body": body,
                    "replayed": receipt.replayed,
                }))?)?))
            })
        },
    )?;
    Ok(bindings)
}
