//! Verify module generation CAS and the execution-to-collection lifecycle cascade.
use billium_core::{DecimalId, PrefixedUlid, ProblemCode};
use billium_platform::{
    BlockerCode, ModuleState, ModuleStatus, ModuleTransitionEvidence, TransitionFacts,
};
use billium_ports::CommandBus;
use billium_store_pg::{
    ModuleOperator, ModuleTransition, PgModuleLifecycle, TenantScope, TenantTx, TransitionModule,
};
use billium_testkit::TestPg19;
use std::{collections::BTreeMap, error::Error};

mod support;
use support::{Fixture, TENANT};

struct Readiness;
impl ModuleTransitionEvidence<TenantTx> for Readiness {
    async fn read(
        &self,
        _: &mut TenantTx,
        module: &str,
        _: ModuleStatus,
        evidence: Option<&str>,
    ) -> Result<Option<TransitionFacts>, ProblemCode> {
        if evidence == Some("missing-child") && module == "collection" {
            return Ok(None);
        }
        let mut facts = TransitionFacts::default();
        if evidence == Some("pending") && module == "collection" {
            facts.counts.insert(BlockerCode::PendingOperations, 1);
        }
        Ok(Some(facts))
    }
}

#[tokio::test]
async fn generation_race_and_evidence_gate_the_entire_cascade() -> Result<(), Box<dyn Error>> {
    let fixture = Fixture::install(TestPg19::shared()?).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(TENANT, "inst", "seller", "test")?;
    let operator = ModuleOperator {
        scope: scope.clone(),
        actor_ref: "operator".into(),
    };
    let mut tx = store.begin_write(&scope).await?;
    sqlx::query("INSERT INTO billium_module_state(id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
        VALUES ('mod_00000000000000000000000001',$1,'inst','execution','accepting',1,1,1),
               ('mod_00000000000000000000000002',$1,'inst','collection','accepting',1,1,1)")
        .bind(TENANT).execute(tx.conn()).await?;
    tx.commit().await?;
    let lifecycle = PgModuleLifecycle::new(store.clone(), Readiness)?;
    let command = |n,
                   module: &str,
                   target,
                   generation,
                   evidence: Option<&str>|
     -> Result<_, Box<dyn Error>> {
        Ok(TransitionModule {
            id: PrefixedUlid::from_parts("cmd", 0, 0, n)?,
            occurred_at: "2026-12-01T00:00:00Z".parse()?,
            request: ModuleTransition {
                module_id: module.into(),
                target,
                expected_generation: DecimalId::new(generation)?,
                evidence_ref: evidence.map(str::to_owned),
                reason: "lifecycle test".into(),
            },
            cascade_ids: BTreeMap::from([(
                "collection".into(),
                PrefixedUlid::from_parts("mtr", 0, 0, 100 + n)?,
            )]),
        })
    };
    use ModuleState::{Draining, RecoveryOnly, Retired};
    let (_, second) = fixture.connect().await?;
    let second = PgModuleLifecycle::new(second, Readiness)?;
    let (a, b) = tokio::join!(
        lifecycle.dispatch(
            &operator,
            "drain-a",
            command(1, "execution", Draining, 1, None)?
        ),
        second.dispatch(
            &operator,
            "drain-b",
            command(2, "execution", Draining, 1, None)?
        )
    );
    let conflict = match (a, b) {
        (Ok(_), Err(e)) | (Err(e), Ok(_)) => e,
        result => panic!("expected exactly one generation advance: {result:?}"),
    };
    assert_eq!(conflict, ProblemCode::IdempotencyConflict.into());
    for (n, evidence, expected) in [
        (3, None, ProblemCode::RecoveryRequired),
        (4, Some("missing-child"), ProblemCode::RecoveryRequired),
        (5, Some("pending"), ProblemCode::ModuleUnavailable),
    ] {
        assert_eq!(
            lifecycle
                .dispatch(
                    &operator,
                    "recover",
                    command(n, "execution", RecoveryOnly, 2, evidence)?
                )
                .await
                .unwrap_err(),
            expected.into()
        );
    }
    lifecycle
        .dispatch(
            &operator,
            "recover",
            command(6, "execution", RecoveryOnly, 2, Some("ready"))?,
        )
        .await
        .unwrap();
    assert_eq!(
        lifecycle
            .dispatch(
                &operator,
                "retire",
                command(7, "execution", Retired, 3, Some("ready"))?
            )
            .await
            .unwrap_err(),
        ProblemCode::ModuleUnavailable.into()
    );
    for (n, module) in [(8, "collection"), (9, "execution")] {
        lifecycle
            .dispatch(
                &operator,
                module,
                command(n, module, Retired, 3, Some("ready"))?,
            )
            .await
            .unwrap();
    }
    let mut read = store.begin_read(&scope).await?;
    let totals: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT
        (SELECT count(*) FROM billium_module_state WHERE generation=4 AND state='retired'),
        (SELECT count(*) FROM billium_module_transitions),
        (SELECT count(*) FROM billium_idempotency_receipt),
        (SELECT count(*) FROM billium_outbox_event WHERE type='platform.module.transitioned')",
    )
    .fetch_one(read.conn())
    .await?;
    assert_eq!(totals, (2, 6, 4, 4));
    Ok(())
}
