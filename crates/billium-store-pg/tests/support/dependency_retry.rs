use super::*;
use billium_store_pg::PgStore;

struct Dependency {
    ready: bool,
}
impl CustodyHandler<TenantTx> for Dependency {
    const MODULES: &'static [&'static str] = &["ledger"];
    async fn apply(
        &self,
        _: &mut TenantTx,
        _: &PrefixedUlid,
        observation: &Observation,
        _: &str,
    ) -> Result<InboxEffect, ProblemCode> {
        if self.ready {
            Ok(InboxEffect::Applied(observation.event_id.clone()))
        } else {
            Ok(InboxEffect::ParkedDependency(
                "2026-01-02T00:00:00Z"
                    .parse()
                    .map_err(|_| ProblemCode::ValidationInvalid)?,
            ))
        }
    }
}

pub(super) async fn verify(
    store: &PgStore,
    ctx: &mut ObservationContext,
) -> Result<(), Box<dyn Error>> {
    let inbox = PgInbox::new(store.clone(), Dependency { ready: false });
    // CustodyProcessorTest: a second event in an occupied source slot never applies.
    let collision = inbox
        .dispatch(
            ctx,
            id("ibx", 20)?.as_str(),
            receive(observation_bytes("fork", "evt-fork", "L1", 1)?, 20)?,
        )
        .await
        .map_err(|p| p.title)?;
    assert_eq!(collision.status.as_deref(), Some("quarantined"));
    ctx.grant.lineage = "L2".into();
    let changed = inbox
        .dispatch(
            ctx,
            id("ibx", 21)?.as_str(),
            receive(observation_bytes("fork", "evt-L2-2", "L2", 2)?, 21)?,
        )
        .await
        .err()
        .ok_or("occupied partition admitted new lineage")?;
    assert_eq!(changed, ProblemCode::ReferenceUnknown.into());
    ctx.grant.lineage = "L1".into();
    for n in [2, 3] {
        let bytes = observation_bytes("dependency", &format!("evt-L1-{n}"), "L1", n)?;
        let seed = u64::try_from(n)? + 30;
        let parked = inbox
            .dispatch(ctx, id("ibx", seed)?.as_str(), receive(bytes, seed)?)
            .await
            .map_err(|p| p.title)?;
        assert_eq!(parked.status.as_deref(), Some("parked_dependency"));
    }
    let ready = PgInbox::new(store.clone(), Dependency { ready: true });
    let retry = async |seed| {
        let result = ready
            .dispatch(
                ctx,
                id("ibx", seed)?.as_str(),
                InboxCommand::Retry {
                    application_id: id("cmd", seed)?,
                    now: "2099-01-01T00:00:00Z".parse()?,
                },
            )
            .await
            .map_err(|p| p.title)?;
        Ok::<_, Box<dyn Error>>(result)
    };
    assert_eq!(retry(33).await?.disposition, CustodyDisposition::Idle);
    for (seed, event) in [(32, "evt-L1-2"), (33, "evt-L1-3")] {
        assert_eq!(retry(seed).await?.result_ref.as_deref(), Some(event));
    }
    Ok(())
}
