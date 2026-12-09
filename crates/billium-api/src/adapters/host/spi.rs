use std::sync::Arc;

use axum::{Extension, Router};
use billium_documents::DocumentCommand;
use billium_execution::{
    ArchivedCallback, DispatchPayment, ExecutionCommand, PaymentIntent, ProviderOperation,
    ReduceCallback, RegisterMerchant,
};
use billium_ports::CommandBus;
use billium_store_pg::{
    ConfiguredRender, ExecutionContext, PgDocumentRendering, PgExecution, RenderCoordinates,
};
use serde::Deserialize;
use serde_json::Value;

use super::{
    CommandRequest, LedgerHost, Outcome, decode, documents, identity, mount, receipt, response,
};

/// Optional SPI entry points and the namespace granted to the signed caller.
#[derive(Default)]
pub struct HostSpi {
    /// Execution service and its authorized namespace and management privilege.
    pub execution: Option<(PgExecution, ExecutionContext)>,
    /// Document rendering, delivery and scoped reads.
    pub rendering: Option<PgDocumentRendering>,
}

impl HostSpi {
    pub(in crate::adapters) fn mount(
        self,
        mut router: Router<Arc<LedgerHost>>,
    ) -> Router<Arc<LedgerHost>> {
        if let Some(execution) = self.execution {
            let execution = Arc::new(execution);
            router = mount(
                router,
                "/billium/v1/sellers/{sellerRef}/execution-commands",
                "execution.host.command.v1",
                true,
                move |host, body| {
                    let execution = execution.clone();
                    Box::pin(async move { payment(host, &execution, body).await })
                },
            );
        }
        if let Some(rendering) = self.rendering {
            let rendering = Arc::new(rendering);
            let reader: Arc<documents::RenderReader> = rendering.clone();
            router = mount(
                router,
                "/billium/v1/sellers/{sellerRef}/render-commands",
                "documents.host.render.v1",
                true,
                move |host, body| {
                    let rendering = rendering.clone();
                    Box::pin(async move { render(host, &rendering, body).await })
                },
            )
            .layer(Extension(reader));
        }
        router
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
enum PaymentCommand {
    RegisterMerchant(RegisterMerchant),
    Reserve(PaymentIntent),
    Dispatch(ProviderOperation),
    ArchiveCallback(ArchivedCallback),
    ReduceCallback(ReduceCallback),
}

async fn payment(
    host: &LedgerHost,
    (service, context): &(PgExecution, ExecutionContext),
    body: Value,
) -> Outcome {
    let CommandRequest {
        command_key,
        command,
    } = decode(body)?;
    let (id, at) = identity()?;
    macro_rules! dispatch {
        ($input:expr) => {
            service
                .dispatch(
                    context,
                    &command_key,
                    ExecutionCommand {
                        id,
                        at,
                        input: $input,
                    },
                )
                .await?
        };
    }
    let result = match command {
        PaymentCommand::RegisterMerchant(input) => dispatch!(input),
        PaymentCommand::Reserve(input) => dispatch!(input),
        PaymentCommand::ArchiveCallback(input) => dispatch!(input),
        PaymentCommand::ReduceCallback(input) => dispatch!(input),
        PaymentCommand::Dispatch(input) => {
            service
                .dispatch(
                    context,
                    &command_key,
                    DispatchPayment {
                        command: ExecutionCommand { id, at, input },
                        outcome_id: identity()?.0,
                    },
                )
                .await?
        }
    };
    receipt(host, result)
}

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
enum RenderCommand {
    RequestRender(RenderCoordinates),
    RecordDeliveryAttempt(billium_documents::RecordDocumentDeliveryAttempt),
}

async fn render(host: &LedgerHost, service: &PgDocumentRendering, body: Value) -> Outcome {
    let CommandRequest {
        command_key,
        command,
    } = decode(body)?;
    let context = &host.context.financial;
    let (id, at) = identity()?;
    match command {
        RenderCommand::RequestRender(input) => {
            let ready = service
                .dispatch(
                    context,
                    &command_key,
                    ConfiguredRender {
                        request: DocumentCommand { id, at, input },
                        completion_id: identity()?.0,
                    },
                )
                .await?;
            response(host, "documents.render.ready.v1", ready)
        }
        RenderCommand::RecordDeliveryAttempt(input) => {
            let attempt = service
                .dispatch(context, &command_key, DocumentCommand { id, at, input })
                .await?;
            response(host, "documents.delivery.queued.v1", attempt)
        }
    }
}
