use super::*;
use billium_usage::{
    AggregateSnapshot, FactV2, MetricReducer, MetricReducerRegistry, MetricReduction,
};
use serde_json::json;

struct CountMembers;
impl MetricReducer for CountMembers {
    fn version(&self) -> ReducerVersion {
        ReducerVersion {
            id: "additive_sum".into(),
            version: 2,
        }
    }
    fn reduce(
        &self,
        policy: &AggregationPolicy,
        _: &AggregateWindow,
        members: &[&FactV2],
    ) -> Result<MetricReduction, ProblemCode> {
        Ok(MetricReduction {
            unscaled: i128::try_from(members.len()).map_err(|_| ProblemCode::ValidationInvalid)?
                * 10_i128.pow(u32::from(policy.quantity_scale)),
            member_set_digest: None,
        })
    }
}

pub(super) async fn revisions(
    fixture: &support::Fixture,
    usage: &PgUsage<&HostEvidence>,
    ctx: &UsageContext,
    original: &AggregateSnapshot,
    host: &HostEvidence,
) -> Result<(), Box<dyn Error>> {
    let (_, store) = fixture.connect().await?;
    let mut registry = MetricReducerRegistry::default();
    registry.register(CountMembers)?;
    let peer = PgUsage::new(store, host).with_reducers(registry);
    let freeze = |n, version, head: Option<String>| -> Result<_, Box<dyn Error>> {
        let mut policy = original.content.policy.clone();
        policy.algorithm.version = version;
        Ok(FreezeAggregate {
            id: PrefixedUlid::from_parts("cmd", 0, 0, n)?,
            received_at: NOW.parse()?,
            input: FreezeAggregateInput {
                window: original.content.window.clone(),
                policy,
                expected_head_digest: head,
            },
        })
    };
    let snapshot =
        |receipt: billium_platform::CommandReceipt| -> Result<ReadAggregate, Box<dyn Error>> {
            let ReceiptResult::Accepted { body, .. } = receipt.result else {
                return Err("freeze refused".into());
            };
            let wire: serde_json::Value = body.decode()?;
            Ok(ReadAggregate {
                snapshot_ref: PrefixedUlid::parse(
                    wire["snapshotRef"].as_str().ok_or("missing snapshot")?,
                )?,
            })
        };
    let parent = &original.content.members[0];
    let mut replacement: serde_json::Value = serde_json::from_slice(ENRICHED)?;
    replacement["revision"] = 2.into();
    replacement["value"]["quantity"] = "7".into();
    replacement["receivedAt"] = "2026-12-01T00:00:00Z".into();
    replacement["correction"] = json!({"correctionRef":"late-1","supersedesRevision":1,"originalFactDigest":parent.fact_digest});
    replacement["digest"] = digest(&replacement, "digest")?.into();
    let mut competing = replacement.clone();
    competing["value"]["quantity"] = "8".into();
    competing["digest"] = digest(&competing, "digest")?.into();
    let (a, b) = tokio::join!(
        usage.dispatch(
            ctx,
            "revision-a",
            submission(50, &serde_json::to_vec(&replacement)?)?
        ),
        peer.dispatch(
            ctx,
            "revision-b",
            submission(51, &serde_json::to_vec(&competing)?)?
        )
    );
    let (winner, quantity) = match (a, b) {
        (Ok(_), Err(p)) if p.code() == ProblemCode::IdempotencyConflict => {
            (replacement, "7.000000000")
        }
        (Err(p), Ok(_)) if p.code() == ProblemCode::IdempotencyConflict => {
            (competing, "8.000000000")
        }
        _ => return Err("expected exactly one admitted revision".into()),
    };
    let latest = usage
        .execute(
            &ctx.scope,
            ReadUsageFact {
                source: parent.source.clone(),
                fact_id: parent.fact_id.clone(),
            },
        )
        .await
        .map_err(|p| p.title)?
        .ok_or("missing replacement")?;
    assert_eq!(latest.original, serde_json::to_vec(&winner)?);
    let mut boundary: serde_json::Value = serde_json::from_slice(ENRICHED)?;
    boundary["factId"] = "exclusive-end".into();
    boundary["eventAt"] = original.content.window.interval.end.to_string().into();
    boundary["value"]["quantity"] = "1000".into();
    boundary["digest"] = digest(&boundary, "digest")?.into();
    let (_, rating_store) = fixture.connect().await?;
    let pricing = billium_store_pg::PgPricing::new(rating_store);
    let read_run = |n| {
        Ok::<_, Box<dyn Error>>(billium_rating::ReplayRating {
            run_ref: PrefixedUlid::from_parts("rat", 0, 0, n)?,
        })
    };
    let prior = pricing
        .execute(&ctx.scope, read_run(14)?)
        .await
        .map_err(|p| p.title)?
        .ok_or("missing original booking")?;
    let book = |n, reference: &str| -> Result<_, Box<dyn Error>> {
        let mut occurrence = prior.basis.occurrence.clone();
        occurrence.occurrence_ref = reference.into();
        Ok(billium_rating::BookRating {
            id: PrefixedUlid::from_parts("cmd", 0, 0, n)?,
            received_at: NOW.parse()?,
            input: billium_rating::BookRatingInput {
                occurrence,
                components: vec![prior.basis.components[0].input.clone()],
            },
        })
    };
    let (snapshot_receipt, boundary_receipt, booking) = tokio::join!(
        peer.dispatch(
            ctx,
            "freeze-revision",
            freeze(52, 1, Some(original.snapshot_digest.clone()))?
        ),
        usage.dispatch(
            ctx,
            "boundary",
            submission(53, &serde_json::to_vec(&boundary)?)?
        ),
        pricing.dispatch(&ctx.scope, "book-old", book(58, "racing-occurrence")?)
    );
    boundary_receipt.map_err(|p| p.title)?;
    match booking {
        Ok(_) => {
            let committed = pricing
                .execute(&ctx.scope, read_run(58)?)
                .await
                .map_err(|p| p.title)?
                .ok_or("missing racing booking")?;
            assert_eq!(committed.result.totals, prior.result.totals);
            assert_eq!(committed.basis.components, prior.basis.components);
        }
        Err(p) => assert_eq!(p.code(), ProblemCode::UsageConflict),
    }
    assert_eq!(
        pricing
            .dispatch(&ctx.scope, "book-stale", book(59, "stale-occurrence")?)
            .await
            .err(),
        Some(ProblemCode::UsageConflict.into())
    );
    let updated = peer
        .execute(
            &ctx.scope,
            snapshot(snapshot_receipt.map_err(|p| p.title)?)?,
        )
        .await
        .map_err(|p| p.title)?
        .ok_or("missing revised aggregate")?;
    assert_eq!(updated.content.quantity, quantity);
    assert_eq!(updated.content.members.len(), 1);
    assert_eq!(updated.content.members[0].revision, 2);
    assert_eq!(
        updated.predecessor_digest.as_ref(),
        Some(&original.snapshot_digest)
    );
    assert_eq!(
        peer.dispatch(
            ctx,
            "stale",
            freeze(54, 2, Some(original.snapshot_digest.clone()))?
        )
        .await
        .err(),
        Some(ProblemCode::UsageConflict.into())
    );
    let counted = peer
        .dispatch(
            ctx,
            "v2",
            freeze(55, 2, Some(updated.snapshot_digest.clone()))?,
        )
        .await
        .map_err(|p| p.title)?;
    let current = peer
        .execute(&ctx.scope, snapshot(counted)?)
        .await
        .map_err(|p| p.title)?
        .ok_or("missing v2")?;
    assert_eq!(current.content.quantity, "1.000000000");
    let read = || ReadAggregate {
        snapshot_ref: original.snapshot_ref.clone(),
    };
    let replay = peer
        .execute(&ctx.scope, read())
        .await
        .map_err(|p| p.title)?
        .ok_or("missing v1")?;
    assert_eq!(
        (replay.content.quantity, replay.snapshot_digest),
        ("12.000000001".into(), original.snapshot_digest.clone())
    );
    for (tenant, seller) in [
        (support::TENANT, "seller-2"),
        ("ten_01J00000000000000000000001", "seller-1"),
    ] {
        let hidden = TenantScope::new(tenant, "usage-installation", seller, "test")?;
        assert!(
            peer.execute(&hidden, read())
                .await
                .map_err(|p| p.title)?
                .is_none()
        );
    }
    let mut evidence: SourceCompleteness =
        serde_json::from_value(serde_json::to_value(&original.frontier.evidence[0])?)?;
    evidence.evidence_seq += 1;
    evidence.status = CompletenessStatus::Delayed;
    evidence.evidence_digest = digest(&evidence, "evidenceDigest")?;
    let (delayed, raced) = tokio::join!(
        usage.dispatch(
            ctx,
            "delay",
            RecordUsageSource {
                id: PrefixedUlid::from_parts("cmd", 0, 0, 56)?,
                received_at: NOW.parse()?,
                record: SourceRecord::Completeness(evidence),
            }
        ),
        peer.dispatch(
            ctx,
            "during-delay",
            freeze(60, 2, Some(current.snapshot_digest.clone()))?
        )
    );
    delayed.map_err(|p| p.title)?;
    match raced {
        Ok(receipt) => {
            let raced = peer
                .execute(&ctx.scope, snapshot(receipt)?)
                .await
                .map_err(|p| p.title)?
                .ok_or("missing concurrent snapshot")?;
            assert_eq!(raced.snapshot_digest, current.snapshot_digest);
        }
        Err(p) => assert_eq!(p.code(), ProblemCode::UsageConflict),
    }
    assert_eq!(
        peer.dispatch(
            ctx,
            "incomplete",
            freeze(57, 2, Some(current.snapshot_digest))?
        )
        .await
        .err(),
        Some(ProblemCode::UsageConflict.into())
    );
    Ok(())
}
