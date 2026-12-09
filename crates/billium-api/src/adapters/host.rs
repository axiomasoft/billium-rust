mod commercial;
mod spi;
pub use spi::HostSpi;
mod lifecycle;
mod receivables;

pub use lifecycle::module_lifecycle_routes;

use std::sync::Arc;

use axum::{Extension, Router, routing::post};
use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::{CommandReceipt, ReceiptResult};
use billium_ports::PortFuture;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{LedgerHost, Outcome, documents, request_id, seller};

type Dispatch = dyn for<'a> Fn(&'a LedgerHost, Value) -> PortFuture<'a, (u16, Value)> + Send + Sync;

#[derive(Clone)]
pub(super) struct HostRoute {
    pub schema: &'static str,
    pub command: bool,
    dispatch: Arc<Dispatch>,
}

impl HostRoute {
    pub(super) async fn dispatch(&self, host: &LedgerHost, body: Value) -> Outcome {
        (self.dispatch)(host, body).await
    }
}

fn mount(
    router: Router<Arc<LedgerHost>>,
    path: &str,
    schema: &'static str,
    command: bool,
    dispatch: impl for<'a> Fn(&'a LedgerHost, Value) -> PortFuture<'a, (u16, Value)>
    + Send
    + Sync
    + 'static,
) -> Router<Arc<LedgerHost>> {
    router.route(
        path,
        post(seller).layer(Extension(HostRoute {
            schema,
            command,
            dispatch: Arc::new(dispatch),
        })),
    )
}

/// Explicit privileges for a trusted seller principal. Disabled routes are absent.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HostOperations {
    /// Commercial pricing, rating and schedule commands and reads.
    pub commercial: bool,
    /// Receivable commands that do not require a separate host SPI.
    pub receivables: bool,
    /// Document catalog, numbering, approval and atomic legal issuance.
    pub documents: bool,
}

impl HostOperations {
    pub(super) fn mount(self, mut router: Router<Arc<LedgerHost>>) -> Router<Arc<LedgerHost>> {
        if self.commercial {
            router = commercial::routes(router);
        }
        if self.receivables {
            router = mount(
                router,
                "/billium/v1/sellers/{sellerRef}/receivable-commands",
                "ledger.receivable.command.v1",
                true,
                |host, body| Box::pin(async move { receivables::command(host, body).await }),
            );
        }
        if self.documents {
            router = mount(
                router,
                "/billium/v1/sellers/{sellerRef}/legal-document-commands",
                "documents.legal.command.v1",
                true,
                |host, body| Box::pin(async move { documents::legal_command(host, body).await }),
            );
            router = mount(
                router,
                "/billium/v1/sellers/{sellerRef}/legal-document-queries",
                "documents.legal.query.v1",
                false,
                |host, body| Box::pin(async move { documents::legal_query(host, body).await }),
            );
        }
        router
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CommandRequest<C> {
    pub command_key: String,
    pub command: C,
}

pub(super) fn decode<T: DeserializeOwned>(body: Value) -> Result<T, ProblemCode> {
    serde_json::from_value(body).map_err(|_| ProblemCode::ValidationInvalid)
}

pub(super) fn identity() -> Result<(PrefixedUlid, UtcTimestamp), ProblemCode> {
    let now = jiff::Timestamp::now();
    Ok((
        request_id(now, "cmd")?,
        format!("{now:.6}")
            .parse()
            .map_err(|_| ProblemCode::LookupUnavailable)?,
    ))
}

pub(super) fn response(host: &LedgerHost, schema: &str, result: impl serde::Serialize) -> Outcome {
    let result = serde_json::to_value(result).map_err(|_| ProblemCode::LookupUnavailable)?;
    Ok((200, host.envelope(schema, json!({"result":result}))?))
}

pub(super) fn receipt(host: &LedgerHost, receipt: CommandReceipt) -> Outcome {
    match receipt.result {
        ReceiptResult::Accepted { class, body } => Ok((200, host.envelope(
            "billium.host.receipt.v1",
            json!({"receiptRef": receipt.id, "replayed": receipt.replayed, "receiptClass":class, "result":body}),
        )?)),
        ReceiptResult::Refused(refused) => Err(refused.into()),
    }
}
