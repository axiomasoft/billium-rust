use std::{sync::Arc, time::Duration};

use billium_core::{ProblemCode, ProblemDetails};
use billium_documents::{
    DeliveryAttempt, DocumentCommand, DocumentDelivery, DocumentRenderer, DocumentScope,
    DocumentStorage, ReadRender, ReadRenderResult, ReadyRender, RecordDocumentDeliveryAttempt,
    RenderDocument, TaxSnapshotPort, produce_artifact,
};
use billium_platform::{CommandReceipt, OperationClass, ReceiptResult, valid_reference};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use serde::de::DeserializeOwned;

use super::{
    PgDocuments,
    configured_render::{ConfiguredRender, Selection},
    render::{self, AttachRender, QueueDelivery, RENDER_MODULES, RenderRequestReceipt},
};
use crate::{
    FinancialContext, PgStore, TenantScope,
    adapters::{control_receipt::with_prefix, financial_runner::admit, query::problem},
};

/// Production render, delivery and read entry points for an installed document host.
/// The host supplies its renderer, scoped storage, relay channel and tax evidence.
pub struct PgDocumentRendering {
    documents: PgDocuments,
    renderer: Arc<dyn DocumentRenderer>,
    storage: Arc<dyn DocumentStorage>,
    delivery: Arc<dyn DocumentDelivery>,
    tax: Arc<dyn TaxSnapshotPort>,
}

impl PgDocumentRendering {
    /// Compose live PostgreSQL with the host's document SPI implementations.
    pub fn new(
        store: PgStore,
        renderer: Arc<dyn DocumentRenderer>,
        storage: Arc<dyn DocumentStorage>,
        delivery: Arc<dyn DocumentDelivery>,
        tax: Arc<dyn TaxSnapshotPort>,
    ) -> Self {
        Self {
            documents: PgDocuments::new(store),
            renderer,
            storage,
            delivery,
            tax,
        }
    }

    /// Register destinations for render request and ready events.
    pub fn with_event_destinations(
        mut self,
        destinations: Vec<String>,
    ) -> Result<Self, ProblemCode> {
        self.documents = self.documents.with_event_destinations(destinations)?;
        Ok(self)
    }
}

impl CommandBus<RenderDocument> for PgDocumentRendering {
    type Context = FinancialContext;
    type Receipt = ReadyRender;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        key: &'a str,
        command: RenderDocument,
    ) -> PortFuture<'a, ReadyRender> {
        Box::pin(async move {
            let at = command.request.at;
            if command.completion_id.prefix() != "cmd"
                || command.completion_id == command.request.id
            {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let receipt: RenderRequestReceipt =
                outcome(self.documents.dispatch(ctx, key, command.request).await?)?;
            self.finish(ctx, receipt, at, command.completion_id).await
        })
    }
}

impl CommandBus<ConfiguredRender> for PgDocumentRendering {
    type Context = FinancialContext;
    type Receipt = ReadyRender;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        key: &'a str,
        command: ConfiguredRender,
    ) -> PortFuture<'a, ReadyRender> {
        Box::pin(async move {
            let at = command.request.at;
            if command.completion_id.prefix() != "cmd"
                || command.completion_id == command.request.id
            {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let receipt = Selection::dispatch(
                &self.documents,
                ctx,
                key,
                command.request,
                self.renderer.as_ref(),
            )
            .await?;
            self.finish(ctx, outcome(receipt)?, at, command.completion_id)
                .await
        })
    }
}

impl PgDocumentRendering {
    fn finish<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        receipt: RenderRequestReceipt,
        at: billium_core::UtcTimestamp,
        completion_id: billium_core::PrefixedUlid,
    ) -> PortFuture<'a, ReadyRender> {
        Box::pin(async move {
            let reference = receipt.render_request_ref;

            let mut tx = self
                .documents
                .store
                .begin_read(&ctx.scope)
                .await
                .map_err(problem)?;
            let ready = render::ready_by_request(&mut tx, &reference).await?;
            tx.commit().await.map_err(problem)?;
            if let Some(ready) = ready {
                return Ok(ready);
            }

            let mut tx = self
                .documents
                .store
                .begin_write(&ctx.scope)
                .await
                .map_err(problem)?;
            admit(
                &mut tx,
                ctx,
                RENDER_MODULES,
                OperationClass::FrozenIntentCompletion,
            )
            .await?;
            let input = render::load_input(&mut tx, &reference).await?;
            tx.commit().await.map_err(problem)?;

            let blob = produce_artifact(
                spi_scope(&ctx.scope),
                &input,
                with_prefix(&reference, "blb")?,
                self.renderer.as_ref(),
                self.storage.as_ref(),
                self.tax.as_ref(),
            )
            .await?;
            outcome(
                self.documents
                    .dispatch(
                        ctx,
                        reference.as_str(),
                        DocumentCommand {
                            id: completion_id,
                            at,
                            input: AttachRender {
                                request: reference.clone(),
                                blob,
                            },
                        },
                    )
                    .await?,
            )
        })
    }
}

impl CommandBus<DocumentCommand<RecordDocumentDeliveryAttempt>> for PgDocumentRendering {
    type Context = FinancialContext;
    type Receipt = DeliveryAttempt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        key: &'a str,
        command: DocumentCommand<RecordDocumentDeliveryAttempt>,
    ) -> PortFuture<'a, DeliveryAttempt> {
        Box::pin(async move {
            let channel = self.delivery.channel().to_owned();
            let bus = PgDocuments::new(self.documents.store.clone())
                .with_event_destinations(vec![channel.clone()])?;
            outcome(
                bus.dispatch(
                    ctx,
                    key,
                    DocumentCommand {
                        id: command.id,
                        at: command.at,
                        input: QueueDelivery {
                            request: command.input.render_request_ref,
                            channel,
                        },
                    },
                )
                .await?,
            )
        })
    }
}

impl SemanticQuery<ReadRender> for PgDocumentRendering {
    type Context = TenantScope;
    type Output = Option<ReadRenderResult>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        query: ReadRender,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let selector = query.selector;
            let ttl = selector.ttl_seconds.map_or(300, |seconds| seconds.get());
            if !(1..=900).contains(&ttl)
                || selector.document_ref.prefix() != "doc"
                || !valid_reference(&selector.template_id)
                || !valid_reference(&selector.locale)
                || selector
                    .render_request_ref
                    .as_ref()
                    .is_some_and(|id| id.prefix() != "rnd")
            {
                return Err(ProblemCode::ValidationInvalid.into());
            }

            let mut tx = self
                .documents
                .store
                .begin_read(scope)
                .await
                .map_err(problem)?;
            let ready = render::select_ready(&mut tx, &selector).await?;
            tx.commit().await.map_err(problem)?;
            let Some(render) = ready else { return Ok(None) };
            let seconds = u64::try_from(ttl).map_err(|_| ProblemCode::ValidationInvalid)?;
            let expiry = query
                .at
                .inner()
                .checked_add(Duration::from_secs(seconds))
                .map_err(|_| ProblemCode::ValidationInvalid)?;
            let expires_at = format!("{expiry:.6}")
                .parse()
                .map_err(|_| ProblemCode::ValidationInvalid)?;
            let temporary_url = self
                .storage
                .issue_read_grant(spi_scope(scope), &render.blob, expires_at)
                .await
                .map_err(|p| p.code())?;
            Ok(Some(ReadRenderResult {
                render,
                temporary_url,
                expires_at,
            }))
        })
    }
}

fn spi_scope(scope: &TenantScope) -> DocumentScope<'_> {
    let (tenant, installation, seller, environment) = scope.parts();
    DocumentScope {
        tenant,
        installation,
        seller,
        environment,
    }
}

fn outcome<T: DeserializeOwned>(receipt: CommandReceipt) -> Result<T, ProblemDetails> {
    match receipt.result {
        ReceiptResult::Accepted { body, .. } => body.decode().map_err(Into::into),
        ReceiptResult::Refused(refusal) => Err(refusal.into()),
    }
}
