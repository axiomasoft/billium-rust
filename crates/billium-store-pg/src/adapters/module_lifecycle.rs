use std::collections::BTreeMap;

use billium_core::{DecimalId, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::{
    BlockerCode, CommandReceipt, JsonObject, ModuleManifest, ModulePreview, ModuleState,
    ModuleStatus, ModuleTransitionEvidence, valid_reference,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use serde::Serialize;

use super::{
    control_receipt::{prepare, record, with_prefix},
    query::problem,
    receipt::{claim, unavailable},
};
use crate::{PgStore, TenantScope, TenantTx};

const KIND: &str = "platform.module.transition";

/// Scope of a host-authorized platform lifecycle operator.
pub struct ModuleOperator {
    /// Authenticated installation and seller.
    pub scope: TenantScope,
    /// Authorized actor recorded in the lifecycle journal.
    pub actor_ref: String,
}

/// A generation-checked lifecycle transition.
pub struct TransitionModule {
    /// Candidate cmd_ receipt identifier.
    pub id: PrefixedUlid,
    /// Injected instant of the transition.
    pub occurred_at: UtcTimestamp,
    /// Module and requested transition.
    pub request: ModuleTransition,
    /// Candidate mtr_ journal IDs for cascaded dependents.
    pub cascade_ids: BTreeMap<String, PrefixedUlid>,
}

/// Lifecycle fields covered by the idempotency digest.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleTransition {
    /// Installed module.
    pub module_id: String,
    /// State to enter.
    pub target: ModuleState,
    /// Expected generation of the requested module.
    pub expected_generation: DecimalId,
    /// Verified by the module evidence port under the barrier.
    pub evidence_ref: Option<String>,
    /// Operator reason.
    pub reason: String,
}

/// Read a module's state and generation, including after retirement.
pub struct ReadModule(pub String);

/// Preview the target state or, with no target, preview uninstall.
pub struct PreviewModule {
    /// Installed module.
    pub module_id: String,
    /// Proposed state.
    pub target: Option<ModuleState>,
    /// Reference the module owner may use to resolve the current facts.
    pub evidence_ref: Option<String>,
}

/// Live command and query entry point for module lifecycle.
pub struct PgModuleLifecycle<E> {
    store: PgStore,
    manifest: &'static ModuleManifest,
    evidence: E,
}

impl<E: ModuleTransitionEvidence<TenantTx>> PgModuleLifecycle<E> {
    /// Bind the restricted store, packaged manifest and owning-module evidence port.
    pub fn new(store: PgStore, evidence: E) -> Result<Self, ProblemCode> {
        Ok(Self {
            store,
            manifest: ModuleManifest::packaged()?,
            evidence,
        })
    }

    async fn preview(
        &self,
        tx: &mut TenantTx,
        states: &BTreeMap<String, ModuleStatus>,
        query: &PreviewModule,
    ) -> Result<ModulePreview, ProblemCode> {
        let current = *states
            .get(&query.module_id)
            .ok_or(ProblemCode::ModuleUnavailable)?;
        let facts = self
            .evidence
            .read(tx, &query.module_id, current, query.evidence_ref.as_deref())
            .await?
            .ok_or(ProblemCode::RecoveryRequired)?;
        let dependents = states
            .iter()
            .filter(|(module, status)| {
                status.state < query.target.unwrap_or(ModuleState::Retired)
                    && self.manifest.depends_on(module, &query.module_id)
            })
            .map(|(module, _)| module.clone())
            .collect();
        let mut preview = self.manifest.preview(
            &query.module_id,
            current.state,
            query.target,
            &facts,
            dependents,
        );
        if query.target == Some(ModuleState::Accepting) {
            let blocked = self
                .manifest
                .prerequisites(&query.module_id)
                .filter(|required| {
                    states
                        .get(*required)
                        .is_none_or(|status| status.state != ModuleState::Accepting)
                })
                .count();
            if blocked > 0 {
                preview.blockers.insert(
                    BlockerCode::DependencyNotAccepting,
                    u32::try_from(blocked).unwrap_or(u32::MAX),
                );
            }
        }
        Ok(preview)
    }
}

impl<E: ModuleTransitionEvidence<TenantTx>> CommandBus<TransitionModule> for PgModuleLifecycle<E> {
    type Context = ModuleOperator;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a ModuleOperator,
        key: &'a str,
        command: TransitionModule,
    ) -> PortFuture<'a, Self::Receipt> {
        Box::pin(async move {
            let mut tx = self.store.begin_write(&ctx.scope).await.map_err(problem)?;
            let req = &command.request;
            let (claimant, key_digest) =
                prepare(command.id.clone(), &[&ctx.scope.installation], key, req)?;
            if let Some(replay) = claim(&mut tx, KIND, &key_digest, &claimant).await? {
                tx.commit().await.map_err(problem)?;
                return Ok(replay);
            }
            module_barrier(&mut tx, true).await?;
            let states = states(&mut tx).await?;
            let current = states
                .get(&req.module_id)
                .ok_or(ProblemCode::ModuleUnavailable)?;
            if current.generation != req.expected_generation {
                return Err(ProblemCode::IdempotencyConflict.into());
            }
            if !valid_reference(&ctx.actor_ref)
                || req.reason.trim().is_empty()
                || req.reason.chars().count() > 1000
                || req.reason.contains('\0')
                || req
                    .evidence_ref
                    .as_deref()
                    .is_some_and(|reference| !valid_reference(reference))
            {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            if req.target >= ModuleState::RecoveryOnly && req.evidence_ref.is_none() {
                return Err(ProblemCode::RecoveryRequired.into());
            }
            let mut query = PreviewModule {
                module_id: req.module_id.clone(),
                target: Some(req.target),
                evidence_ref: req.evidence_ref.clone(),
            };
            let preview = self.preview(&mut tx, &states, &query).await?;
            if !preview.blockers.is_empty() {
                return Err(ProblemCode::ModuleUnavailable.into());
            }

            let root_id = with_prefix(claimant.id(), "mtr")?;
            let mut moves = BTreeMap::from([(req.module_id.as_str(), &root_id)]);
            for module in &preview.cascade {
                query.module_id.clone_from(module);
                let child = self.preview(&mut tx, &states, &query).await?;
                if !child.blockers.is_empty()
                    || child.cascade.iter().any(|id| !preview.cascade.contains(id))
                {
                    return Err(ProblemCode::ModuleUnavailable.into());
                }
                moves.insert(
                    module,
                    command
                        .cascade_ids
                        .get(module)
                        .ok_or(ProblemCode::ValidationInvalid)?,
                );
            }
            let mut journal = Vec::new();
            for (module, id) in moves {
                journal.push(
                    transition(&mut tx, ctx, key, module, id, states[module], &command).await?,
                );
            }
            #[derive(Serialize)]
            struct Changes {
                transitions: Vec<ChangedModule>,
            }
            let receipt = record(
                &mut tx,
                &claimant,
                "platform.module_transition",
                JsonObject::encode(&Changes {
                    transitions: journal,
                })?,
                Some(("platform.module.transitioned", command.occurred_at)),
            )
            .await?;
            tx.commit().await.map_err(problem)?;
            Ok(receipt)
        })
    }
}

impl<E: ModuleTransitionEvidence<TenantTx>> SemanticQuery<ReadModule> for PgModuleLifecycle<E> {
    type Context = TenantScope;
    type Output = Option<ModuleStatus>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        query: ReadModule,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let state = states(&mut tx).await?.remove(&query.0);
            tx.commit().await.map_err(problem)?;
            Ok(state)
        })
    }
}

impl<E: ModuleTransitionEvidence<TenantTx>> SemanticQuery<PreviewModule> for PgModuleLifecycle<E> {
    type Context = TenantScope;
    type Output = ModulePreview;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        query: PreviewModule,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let states = states(&mut tx).await?;
            let preview = self.preview(&mut tx, &states, &query).await?;
            tx.commit().await.map_err(problem)?;
            Ok(preview)
        })
    }
}

async fn states(tx: &mut TenantTx) -> Result<BTreeMap<String, ModuleStatus>, ProblemCode> {
    let rows = sqlx::query_as::<_, (String, String, i64)>(
        "SELECT module_id,state,generation FROM billium_module_state ORDER BY module_id",
    )
    .fetch_all(tx.conn())
    .await
    .map_err(unavailable)?;
    rows.into_iter()
        .map(|(module, state, generation)| {
            Ok((
                module,
                ModuleStatus {
                    state: ModuleState::from_stored(&state)
                        .ok_or(ProblemCode::LookupUnavailable)?,
                    generation: DecimalId::new(generation)
                        .map_err(|_| ProblemCode::LookupUnavailable)?,
                },
            ))
        })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChangedModule {
    module_id: String,
    transition_ref: String,
    from: ModuleState,
    to: ModuleState,
    generation: DecimalId,
}

async fn transition(
    tx: &mut TenantTx,
    ctx: &ModuleOperator,
    key: &str,
    module: &str,
    id: &PrefixedUlid,
    current: ModuleStatus,
    command: &TransitionModule,
) -> Result<ChangedModule, ProblemCode> {
    let req = &command.request;
    let now = command.occurred_at.to_string();
    let reference = if module == req.module_id {
        key.into()
    } else {
        format!("{key}#{module}")
    };
    if id.prefix() != "mtr" || !valid_reference(&reference) {
        return Err(ProblemCode::ValidationInvalid);
    }
    let generation = current
        .generation
        .get()
        .checked_add(1)
        .and_then(|next| DecimalId::new(next).ok())
        .ok_or(ProblemCode::ModuleUnavailable)?;
    let count = sqlx::query(
        "UPDATE billium_module_state SET state=$2,generation=$3,last_transition_ref=$4,
         updated_at=$5::text::timestamptz WHERE module_id=$1 AND generation=$6",
    )
    .bind(module)
    .bind(req.target.as_str())
    .bind(generation.get())
    .bind(&reference)
    .bind(&now)
    .bind(current.generation.get())
    .execute(tx.conn())
    .await
    .map_err(unavailable)?
    .rows_affected();
    if count != 1 {
        return Err(ProblemCode::IdempotencyConflict);
    }
    sqlx::query(
        "INSERT INTO billium_module_transitions (id,tenant_id,installation_ref,transition_ref,module_id,
         from_state,to_state,from_generation,to_generation,actor_ref,evidence_ref,reason,occurred_at)
         VALUES ($1,current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),
                 $2,$3,$4,$5,$6,$7,$8,$9,$10,$11::text::timestamptz)")
         .bind(id.as_str()).bind(&reference).bind(module).bind(current.state.as_str()).bind(req.target.as_str())
         .bind(current.generation.get()).bind(generation.get()).bind(&ctx.actor_ref).bind(&req.evidence_ref)
         .bind(&req.reason).bind(&now).execute(tx.conn()).await.map_err(unavailable)?;
    Ok(ChangedModule {
        module_id: module.into(),
        transition_ref: reference,
        from: current.state,
        to: req.target,
        generation,
    })
}

pub(super) async fn module_barrier(tx: &mut TenantTx, exclusive: bool) -> Result<(), ProblemCode> {
    // All participants take this before reading module rows, after their idempotency claim.
    sqlx::query(
        "SELECT CASE WHEN $1 THEN pg_advisory_xact_lock(lock_id) ELSE pg_advisory_xact_lock_shared(lock_id) END
         FROM (SELECT hashtextextended(json_build_array('billium.module',
            current_setting('billium.tenant_id'),current_setting('billium.installation_ref'))::text,0) AS lock_id) AS scope")
         .bind(exclusive).execute(tx.conn()).await.map_err(unavailable)?;
    Ok(())
}
