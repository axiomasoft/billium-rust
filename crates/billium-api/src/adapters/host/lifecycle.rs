use std::sync::Arc;

use axum::Router;
use billium_core::{DecimalId, ProblemCode};
use billium_platform::{ModuleState, ModuleTransitionEvidence, valid_reference};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{
    ModuleOperator, ModuleTransition, PgModuleLifecycle, PreviewModule, ReadModule, TenantTx,
    TransitionModule,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{CommandRequest, LedgerHost, Outcome, decode, identity, mount, receipt, response};
use crate::adapters::request_id;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Transition {
    module_id: String,
    target: ModuleState,
    expected_generation: DecimalId,
    evidence_ref: Option<String>,
    reason: String,
    #[serde(default)]
    cascade_modules: Vec<String>,
}

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Query {
    Read(String),
    Preview {
        module_id: String,
        target: Option<ModuleState>,
        evidence_ref: Option<String>,
    },
}

/// Build signed installation-wide lifecycle routes for a dedicated operator key.
/// The owning modules must supply transactional evidence through the admitted service.
pub fn module_lifecycle_routes<E: ModuleTransitionEvidence<TenantTx> + 'static>(
    host: LedgerHost,
    actor_ref: &str,
    evidence: E,
) -> Result<Router, ProblemCode> {
    if !valid_reference(actor_ref) {
        return Err(ProblemCode::ValidationInvalid);
    }
    let operator = Arc::new(ModuleOperator {
        scope: host.context.financial.scope.clone(),
        actor_ref: actor_ref.into(),
    });
    let service = Arc::new(PgModuleLifecycle::new(host.store.clone(), evidence)?);
    let commands = service.clone();
    let router = mount(
        Router::new(),
        "/billium/v1/sellers/{sellerRef}/module-transitions",
        "platform.module.transition.v1",
        true,
        move |host, body| {
            let service = commands.clone();
            let operator = operator.clone();
            Box::pin(async move { transition(host, &service, &operator, body).await })
        },
    );
    Ok(mount(
        router,
        "/billium/v1/sellers/{sellerRef}/module-queries",
        "platform.module.query.v1",
        false,
        move |host, body| {
            let service = service.clone();
            Box::pin(async move { query(host, &service, body).await })
        },
    )
    .with_state(Arc::new(host)))
}

async fn transition<E: ModuleTransitionEvidence<TenantTx>>(
    host: &LedgerHost,
    service: &PgModuleLifecycle<E>,
    operator: &ModuleOperator,
    body: Value,
) -> Outcome {
    let CommandRequest {
        command_key,
        command,
    } = decode::<CommandRequest<Transition>>(body)?;
    let (id, occurred_at) = identity()?;
    let now = occurred_at.inner();
    let manifest = billium_platform::ModuleManifest::packaged()?;
    let cascade_ids = command
        .cascade_modules
        .into_iter()
        .map(|module| {
            if !manifest.depends_on(&module, &command.module_id) {
                return Err(ProblemCode::ValidationInvalid);
            }
            Ok((module, request_id(now, "mtr")?))
        })
        .collect::<Result<_, ProblemCode>>()?;
    let result = service
        .dispatch(
            operator,
            &command_key,
            TransitionModule {
                id,
                occurred_at,
                request: ModuleTransition {
                    module_id: command.module_id,
                    target: command.target,
                    expected_generation: command.expected_generation,
                    evidence_ref: command.evidence_ref,
                    reason: command.reason,
                },
                cascade_ids,
            },
        )
        .await?;
    receipt(host, result)
}

async fn query<E: ModuleTransitionEvidence<TenantTx>>(
    host: &LedgerHost,
    service: &PgModuleLifecycle<E>,
    mut body: Value,
) -> Outcome {
    let scope = &host.context.financial.scope;
    let result = match decode(body["query"].take())? {
        Query::Read(module) => {
            let status = service
                .execute(scope, ReadModule(module))
                .await?
                .ok_or(ProblemCode::ReferenceUnknown)?;
            json!({"state":status.state,"generation":status.generation})
        }
        Query::Preview {
            module_id,
            target,
            evidence_ref,
        } => {
            let preview = service
                .execute(
                    scope,
                    PreviewModule {
                        module_id,
                        target,
                        evidence_ref,
                    },
                )
                .await?;
            json!({"blockers":preview.blockers,"cascade":preview.cascade,"stillServed":preview.still_served})
        }
    };
    response(host, "platform.module.result.v1", result)
}
