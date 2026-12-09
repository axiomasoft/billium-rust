use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp, scan_json_strict};
use billium_platform::{
    AppliedCommand, CommandReceipt, FinancialCommand, FinancialTransaction, JsonObject,
    OutboxEvent, ReceiptResult, valid_reference,
};
use serde::Serialize;

use super::receipt::complete;
use crate::TenantTx;

pub(super) fn prepare(
    id: PrefixedUlid,
    scope: &[&str],
    key: &str,
    input: &impl Serialize,
) -> Result<(FinancialCommand, String), ProblemCode> {
    let namespaced_key = scoped_key(scope, key)?;
    let body = serde_json::to_vec(input).map_err(|_| ProblemCode::ValidationInvalid)?;
    Ok((FinancialCommand::new(id, &body)?, namespaced_key))
}

pub(super) fn scoped_key(scope: &[&str], key: &str) -> Result<String, ProblemCode> {
    if !valid_reference(key) {
        return Err(ProblemCode::ValidationInvalid);
    }
    let bytes = serde_json::to_vec(&(scope, key)).map_err(|_| ProblemCode::ValidationInvalid)?;
    scan_json_strict(&bytes)
        .and_then(|document| document.envelope_digest("digest"))
        .map_err(|_| ProblemCode::ValidationInvalid)
}

pub(super) fn with_prefix(id: &PrefixedUlid, prefix: &str) -> Result<PrefixedUlid, ProblemCode> {
    let (_, digits) = id
        .as_str()
        .split_once('_')
        .ok_or(ProblemCode::ValidationInvalid)?;
    PrefixedUlid::parse(&format!("{prefix}_{digits}")).map_err(|_| ProblemCode::ValidationInvalid)
}

pub(super) async fn record(
    tx: &mut TenantTx,
    command: &FinancialCommand,
    class: &str,
    body: JsonObject,
    publish: Option<(&str, UtcTimestamp)>,
) -> Result<CommandReceipt, ProblemCode> {
    if let Some((topic, occurred_at)) = publish {
        tx.append_event(
            command.id(),
            &OutboxEvent {
                id: with_prefix(command.id(), "evt")?,
                topic: topic.into(),
                occurred_at,
                payload: body.clone(),
            },
        )
        .await?;
    }
    let result = ReceiptResult::Accepted {
        class: class.into(),
        body,
    };
    complete(tx, command, &result, None).await?;
    Ok(CommandReceipt {
        id: command.id().clone(),
        replayed: false,
        result,
    })
}

pub(super) fn applied(
    cmd: &FinancialCommand,
    class: &str,
    body: JsonObject,
    at: UtcTimestamp,
    publish: bool,
) -> Result<AppliedCommand, ProblemCode> {
    let events = if publish {
        vec![OutboxEvent {
            id: with_prefix(cmd.id(), "evt")?,
            topic: class.into(),
            occurred_at: at,
            payload: body.clone(),
        }]
    } else {
        Vec::new()
    };
    Ok(AppliedCommand {
        class: class.into(),
        body,
        events,
    })
}
