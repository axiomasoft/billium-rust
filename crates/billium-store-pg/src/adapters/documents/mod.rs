mod catalog;
mod configured_render;
pub use configured_render::{ConfiguredRender, RenderCoordinates};
mod issue;
mod render;
mod render_workflow;

pub use render_workflow::PgDocumentRendering;

use std::{future::Future, marker::PhantomData};

use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp, scan_json_strict};
use billium_documents::{
    DocumentCommand, LegalDocument, NumberJournalEntry, ReadLegalDocument, ReadNumberJournal,
};
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
    JsonObject, OperationClass,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use serde::{Serialize, de::DeserializeOwned};

use super::{
    control_receipt::prepare, publication::checked_destinations, query::problem,
    receipt::unavailable, receivables::project_invoice_issue,
};
use crate::{FinancialContext, PgFinancialRunner, PgStore, TenantScope, TenantTx};

/// Production document commands and reads for an installed billing host.
pub struct PgDocuments {
    store: PgStore,
    destinations: Vec<String>,
}

impl PgDocuments {
    /// Bind the restricted application pool and schema used by the document module.
    pub fn new(store: PgStore) -> Self {
        Self {
            store,
            destinations: Vec::new(),
        }
    }

    /// Register destinations for document and ledger publications by this issuer.
    pub fn with_event_destinations(
        mut self,
        destinations: Vec<String>,
    ) -> Result<Self, ProblemCode> {
        self.destinations = checked_destinations(destinations)?;
        Ok(self)
    }
}

trait DocumentMutation: Serialize + DeserializeOwned + Send + Sync + 'static {
    const KIND: &'static str;
    const CLASS: OperationClass = OperationClass::NewIntent;

    fn apply(
        self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        at: UtcTimestamp,
    ) -> impl Future<Output = Result<AppliedCommand, ProblemCode>> + Send;
}

struct Handler<C>(UtcTimestamp, PhantomData<C>);

impl<C: DocumentMutation> FinancialOperation<TenantTx> for Handler<C> {
    const KIND: &'static str = C::KIND;
    const CLASS: OperationClass = C::CLASS;
    const MODULES: &'static [&'static str] = &["platform", "ledger", "documents"];

    async fn apply(
        &self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let input: C = command.input().decode()?;
        Ok(input.apply(tx, command, self.0).await?)
    }

    async fn project(
        &self,
        tx: &mut TenantTx,
        command: &FinancialCommand,
        applied: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        project_invoice_issue(tx, command, &applied.events).await
    }
}

impl<C: DocumentMutation> CommandBus<DocumentCommand<C>> for PgDocuments {
    type Context = FinancialContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        context: &'a FinancialContext,
        key: &'a str,
        command: DocumentCommand<C>,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            let (claimant, key) = prepare(
                command.id,
                &[&context.scope.installation],
                key,
                &command.input,
            )?;
            PgFinancialRunner::new(self.store.clone(), Handler::<C>(command.at, PhantomData))
                .with_event_destinations(self.destinations.clone())?
                .dispatch(context, &key, claimant)
                .await
        })
    }
}

fn decode<T: DeserializeOwned>(body: &str) -> Result<T, ProblemCode> {
    scan_json_strict(body.as_bytes())
        .and_then(|document| document.decode().map_err(Into::into))
        .map_err(|_| ProblemCode::LookupUnavailable)
}

fn accepted(class: &str, body: &impl Serialize) -> Result<AppliedCommand, ProblemCode> {
    Ok(AppliedCommand {
        class: class.into(),
        body: JsonObject::encode(body)?,
        events: Vec::new(),
    })
}

impl SemanticQuery<ReadLegalDocument> for PgDocuments {
    type Context = TenantScope;
    type Output = Option<LegalDocument>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        query: ReadLegalDocument,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let document = issue::load_document(&mut tx, &query.0).await?;
            tx.commit().await.map_err(problem)?;
            Ok(document)
        })
    }
}

impl SemanticQuery<ReadNumberJournal> for PgDocuments {
    type Context = TenantScope;
    type Output = Vec<NumberJournalEntry>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        query: ReadNumberJournal,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let rows: Vec<(String, String)> = sqlx::query_as(
                "SELECT document_id,body FROM billium_document_number_journal
                 WHERE series_ref=$1 AND period_key=$2 ORDER BY sequence_number",
            )
            .bind(query.series_ref.as_str())
            .bind(query.period_key)
            .fetch_all(tx.conn())
            .await
            .map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(rows
                .into_iter()
                .map(|(document, body)| {
                    Ok(NumberJournalEntry {
                        legal_document_ref: PrefixedUlid::parse_with_prefix("doc", &document)
                            .map_err(|_| ProblemCode::LookupUnavailable)?,
                        number: decode(&body)?,
                    })
                })
                .collect::<Result<_, ProblemCode>>()?)
        })
    }
}
