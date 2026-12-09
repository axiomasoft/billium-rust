use billium_core::{PrefixedUlid, ProblemCode, ProblemDetails, UtcTimestamp};
use billium_documents::{DocumentCommand, DocumentRenderer, RenderVersion, RequestRender};
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
};
use billium_ports::CommandBus;
use serde::{Deserialize, Serialize};

use super::{DocumentMutation, PgDocuments, render::RENDER_MODULES};
use crate::{FinancialContext, PgFinancialRunner, TenantTx, adapters::control_receipt::prepare};

/// Render coordinates. An omitted renderer selects the configured revision on first admission.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderCoordinates {
    /// Issued document.
    pub legal_document_ref: PrefixedUlid,
    /// Published template.
    pub template: RenderVersion,
    /// Explicit renderer revision when the caller already knows it.
    pub renderer: Option<RenderVersion>,
    /// Render locale.
    pub locale: String,
}

/// Admit a configured render and complete the resulting frozen work.
pub struct ConfiguredRender {
    /// Caller coordinates and their receipt candidate.
    pub request: DocumentCommand<RenderCoordinates>,
    /// Receipt candidate for attaching the artifact.
    pub completion_id: PrefixedUlid,
}

pub(super) struct Selection<'a>(UtcTimestamp, &'a dyn DocumentRenderer);

impl Selection<'_> {
    pub(super) async fn dispatch(
        documents: &PgDocuments,
        context: &FinancialContext,
        key: &str,
        command: DocumentCommand<RenderCoordinates>,
        renderer: &dyn DocumentRenderer,
    ) -> Result<CommandReceipt, ProblemDetails> {
        let scope = [&context.scope.installation[..]];
        let (claim, key) = prepare(command.id, &scope, key, &command.input)?;
        PgFinancialRunner::new(documents.store.clone(), Selection(command.at, renderer))
            .with_event_destinations(documents.destinations.clone())?
            .dispatch(context, &key, claim)
            .await
    }
}

impl FinancialOperation<TenantTx> for Selection<'_> {
    const KIND: &'static str = "documents.render.configured.v1";
    const MODULES: &'static [&'static str] = RENDER_MODULES;

    async fn apply(
        &self,
        tx: &mut TenantTx,
        claim: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let input: RenderCoordinates = claim.input().decode()?;
        let request = RequestRender {
            legal_document_ref: input.legal_document_ref,
            template: input.template,
            renderer: input.renderer.unwrap_or_else(|| self.1.version().clone()),
            locale: input.locale,
        };
        if !self.1.supports(&request.renderer) {
            return Err(ProblemCode::CapabilityUnsupported.into());
        }
        let body = serde_json::to_vec(&request).map_err(|_| ProblemCode::ValidationInvalid)?;
        let resolved = FinancialCommand::new(claim.id().clone(), &body)?;
        Ok(request.apply(tx, &resolved, self.0).await?)
    }

    async fn project(
        &self,
        _: &mut TenantTx,
        _: &FinancialCommand,
        _: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        Ok(())
    }
}
