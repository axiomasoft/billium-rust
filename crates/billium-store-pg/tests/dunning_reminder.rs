//! PHP a3910f4 CollectionInterventionTest: one stable message, an ACK and an unchanged debt.

use std::{
    error::Error,
    sync::{Arc, Mutex},
    time::Duration,
};

use billium_collection::{
    ApplyManualIntervention, CollectionNotification, CollectionNotificationPort, DunningAction,
    DunningPolicy, DunningPolicyStep, DunningStatus, ManualOverride, MigrateDunningCasePolicy,
    NotificationChannel, OpenDunningCase, ReadDunningCase, RunDunningStep,
};
use billium_core::{DecimalId, Money, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_execution::ExecutionCommand;
use billium_ledger::{DuePolicy, RecordObligation, prepare_command};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_store_pg::{
    ExecutionContext, FinancialContext, PgDunning, PgFinancialRunner, ReceivableHandler,
    TenantScope,
};
use billium_testkit::TestPg19;

#[path = "support/active_session.rs"]
mod active_session;
#[path = "support/foreign_scopes.rs"]
mod isolation;
#[path = "support/receivables.rs"]
mod ledger_fixture;
#[path = "support/smoke_timer.rs"]
mod smoke_timer;
use smoke_timer::smoke;
mod support;
use ledger_fixture::{accepted, context, id};

#[derive(Default)]
struct Transport {
    attempts: Mutex<Vec<CollectionNotification>>,
    sent: tokio::sync::Notify,
    lose_ack: tokio::sync::Notify,
}

impl CollectionNotificationPort<FinancialContext> for Transport {
    fn deliver<'a>(
        &'a self,
        _: &'a FinancialContext,
        message: &'a CollectionNotification,
    ) -> PortFuture<'a, ()> {
        Box::pin(async move {
            let first = {
                let mut attempts = self
                    .attempts
                    .lock()
                    .map_err(|_| ProblemCode::LookupUnavailable)?;
                attempts.push(message.clone());
                attempts.len() == 1
            };
            if first {
                self.sent.notify_one();
                self.lose_ack.notified().await;
                return Err(ProblemCode::LookupUnavailable.into());
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn one_overdue_step_delivers_one_reminder_and_commits_the_ack() -> Result<(), Box<dyn Error>>
{
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "inst", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query("INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
        VALUES ('mod_01J00000000000000000000002',$1,'inst','execution','accepting',1,1,1),
               ('mod_01J00000000000000000000003',$1,'inst','collection','accepting',1,1,1)")
        .bind(support::TENANT).execute(setup.conn()).await?;
    let due: String = sqlx::query_scalar(
        "SELECT to_char((clock_timestamp() - interval '120 seconds') AT TIME ZONE 'UTC',
                        'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
    )
    .fetch_one(setup.conn())
    .await?;
    setup.commit().await?;

    let due: UtcTimestamp = due.parse()?;
    let at = billium_collection::add_seconds(due, 90)?;
    let financial = context(&scope)?;
    let operator = ExecutionContext::new(financial.clone(), "collection-ops", true)?;
    let ledger = PgFinancialRunner::new(
        store.clone(),
        ReceivableHandler::<RecordObligation>::new(at),
    );
    let money = Money::new(5000, "RUB".parse()?);
    let digest = format!("sha256:{}", "a".repeat(64));
    let recorded = ledger
        .dispatch(
            &financial,
            "reminder-debt",
            prepare_command(
                id(1)?,
                &RecordObligation {
                    billing_account_ref: "account-a".into(),
                    obligation_ref: "overdue-debt".into(),
                    basis_ref: "basis-a".into(),
                    customer_ref: "customer:alpha".into(),
                    component_ref: "component-a".into(),
                    money,
                    terms_digest: digest.clone(),
                    price_version_ref: None,
                    tax_snapshot_ref: None,
                    due_policy: Some(DuePolicy {
                        due_policy_version: "v1".into(),
                        source_policy_ref: "invoice-terms".into(),
                        source_policy_snapshot_digest: digest,
                        due_at: Some(due),
                        collection_eligible_at: Some(due),
                    }),
                },
            )?,
        )
        .await
        .map_err(|p| format!("{p:?}"))?;
    accepted(&recorded)?;

    let transport = Arc::new(Transport::default());
    let reminders = PgDunning::new(store.clone(), transport.clone());
    let published = reminders
        .dispatch(
            &operator,
            "reminder-policy",
            ExecutionCommand {
                id: id(2)?,
                at,
                input: DunningAction::RegisterPolicy(DunningPolicy {
                    policy_ref: "standard-reminders".into(),
                    version: DecimalId::new(1)?,
                    minimum_outstanding: Money::new(1, money.currency),
                    recovery_horizon_seconds: 3600,
                    steps: vec![DunningPolicyStep {
                        delay_seconds: 60,
                        template_ref: "dunning_reminder".into(),
                        template_revision: "v1".into(),
                        channel: NotificationChannel::Email,
                    }],
                }),
            },
        )
        .await
        .map_err(|p| format!("{p:?}"))?;
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Published {
        policy_version_ref: PrefixedUlid,
    }
    let published: Published = accepted(&published)?.decode()?;
    let opened = reminders
        .dispatch(
            &operator,
            "reminder-case",
            ExecutionCommand {
                id: id(3)?,
                at,
                input: DunningAction::OpenCase(OpenDunningCase {
                    obligation_ref: "overdue-debt".into(),
                    policy_version_ref: published.policy_version_ref.clone(),
                }),
            },
        )
        .await
        .map_err(|p| format!("{p:?}"))?;
    let case_ref = PrefixedUlid::from_parts("dnc", 0, 0, 3)?;
    accepted(&opened)?;

    let run = |instant, claim, completion| -> Result<RunDunningStep, Box<dyn Error>> {
        Ok(RunDunningStep {
            claim_id: id(claim)?,
            completion_id: id(completion)?,
            case_ref: case_ref.clone(),
            at: instant,
        })
    };
    let early = reminders
        .dispatch(&operator, "early", run(due, 4, 5)?)
        .await
        .map_err(|p| format!("{p:?}"))?;
    assert_eq!(
        accepted(&early).err(),
        Some(ProblemCode::OperationFinancialHold)
    );
    let manage = async |n, key, action| {
        reminders
            .dispatch(
                &operator,
                key,
                ExecutionCommand {
                    id: id(n)?,
                    at,
                    input: action,
                },
            )
            .await
            .map_err(|p| -> Box<dyn Error> { p.title.into() })
    };
    let intervention = |revision, action| -> Result<_, Box<dyn Error>> {
        Ok(DunningAction::Intervene(ApplyManualIntervention {
            case_ref: case_ref.clone(),
            expected_revision: DecimalId::new(revision)?,
            action,
            reason: "customer-request".into(),
            evidence_ref: "operator-ticket".into(),
        }))
    };
    accepted(&manage(20, "pause", intervention(1, ManualOverride::PauseCase)?).await?)?;
    let new_policy = manage(
        21,
        "publish-v2",
        DunningAction::RegisterPolicy(DunningPolicy {
            policy_ref: "standard-reminders".into(),
            version: DecimalId::new(2)?,
            minimum_outstanding: Money::new(1, money.currency),
            recovery_horizon_seconds: 3600,
            steps: vec![DunningPolicyStep {
                delay_seconds: 0,
                template_ref: "dunning_reminder".into(),
                template_revision: "v2".into(),
                channel: NotificationChannel::Email,
            }],
        }),
    )
    .await?;
    let upgraded: Published = accepted(&new_policy)?.decode()?;
    let migrate = |revision| -> Result<_, Box<dyn Error>> {
        Ok(DunningAction::MigratePolicy(MigrateDunningCasePolicy {
            case_ref: case_ref.clone(),
            expected_revision: DecimalId::new(revision)?,
            policy_version_ref: upgraded.policy_version_ref.clone(),
        }))
    };
    let stale = manage(22, "stale-migration", migrate(1)?)
        .await
        .err()
        .ok_or("stale policy migration accepted")?;
    assert_eq!(stale.to_string(), ProblemCode::IdempotencyConflict.as_str());
    let migrated = manage(23, "migrate", migrate(2)?).await?;
    let audit: serde_json::Value = accepted(&migrated)?.decode()?;
    assert_eq!(
        audit["previousPolicyVersionRef"],
        published.policy_version_ref.as_str()
    );
    let resumed = manage(24, "resume", intervention(3, ManualOverride::ResumeCase)?).await?;
    let audit: serde_json::Value = accepted(&resumed)?.decode()?;
    assert_eq!(audit["signalKind"], "manual_intervention");
    assert_eq!(audit["intervention"]["evidenceRef"], "operator-ticket");
    let at = audit["case"]["nextAttemptAt"]
        .as_str()
        .ok_or("missing rescheduled time")?
        .parse()?;
    let expired_policy = DunningPolicy {
        policy_ref: "short-horizon".into(),
        version: DecimalId::new(1)?,
        minimum_outstanding: Money::new(1, money.currency),
        recovery_horizon_seconds: 1,
        steps: vec![DunningPolicyStep {
            delay_seconds: 0,
            template_ref: "dunning_reminder".into(),
            template_revision: "v2".into(),
            channel: NotificationChannel::Email,
        }],
    };

    let published = manage(
        25,
        "expired-policy",
        DunningAction::RegisterPolicy(expired_policy),
    )
    .await?;
    let expired: Published = accepted(&published)?.decode()?;
    let refused = manage(
        26,
        "expired-case",
        DunningAction::OpenCase(OpenDunningCase {
            obligation_ref: "overdue-debt".into(),
            policy_version_ref: expired.policy_version_ref,
        }),
    )
    .await?;
    assert_eq!(
        accepted(&refused).err(),
        Some(ProblemCode::OperationFinancialHold)
    );
    let adjustment = billium_ledger::AdjustObligation {
        billing_account_ref: "account-a".into(),
        adjustment_ref: "revised-terms".into(),
        obligation_ref: "overdue-debt".into(),
        money: Money::new(-200, money.currency),
        cause_ref: "adjusted-terms".into(),
    };
    let adjusted = PgFinancialRunner::new(
        store.clone(),
        ReceivableHandler::<billium_ledger::AdjustObligation>::new(at),
    )
    .dispatch(&financial, "adjust", prepare_command(id(27)?, &adjustment)?)
    .await
    .map_err(|p| p.title)?;
    accepted(&adjusted)?;
    let competing = PgDunning::new(fixture.connect().await?.1, transport.clone());
    {
        let first = reminders.dispatch(&operator, "due", run(at, 6, 7)?);
        tokio::pin!(first);
        tokio::select! {
            result = &mut first => return Err(format!("transport returned before competing claim: {result:?}").into()),
            ready = tokio::time::timeout(Duration::from_secs(3),transport.sent.notified()) => {ready?;}
        }
        assert_eq!(
            competing
                .dispatch(&operator, "competing", run(at, 12, 13)?)
                .await
                .unwrap_err()
                .code(),
            ProblemCode::IdempotencyInFlight
        );
        transport.lose_ack.notify_one();
        assert_eq!(
            first.await.unwrap_err().code(),
            ProblemCode::LookupUnavailable
        );
    }
    drop(reminders);
    pg.restart()?;
    let reminders = PgDunning::new(fixture.connect().await?.1, transport.clone());
    assert_eq!(
        reminders
            .dispatch(&operator, "due", run(at, 6, 7)?)
            .await
            .unwrap_err()
            .code(),
        ProblemCode::RecoveryRequired
    );
    let mut tx = store.begin_write(&scope).await?;
    assert_eq!(sqlx::query("UPDATE billium_collection_step SET lease_until=transaction_timestamp() WHERE lease_id=$1 AND delivered_at IS NULL")
        .bind(id(6)?.as_str()).execute(tx.conn()).await?.rows_affected(),1);
    tx.commit().await?;
    let result = smoke(reminders.dispatch(&operator, "reclaimed", run(at, 10, 11)?))
        .await?
        .map_err(|p| format!("{p:?}"))?;
    accepted(&result)?;
    let replay = reminders
        .dispatch(&operator, "reclaimed", run(at, 10, 11)?)
        .await
        .map_err(|p| format!("{p:?}"))?;
    assert!(replay.replayed);
    assert_eq!(result.result, replay.result);
    assert_eq!(
        reminders
            .dispatch(&operator, "due", run(at, 6, 7)?)
            .await
            .unwrap_err()
            .code(),
        ProblemCode::RecoveryRequired
    );
    let fresh_poll = reminders
        .dispatch(&operator, "poll-again", run(at, 8, 9)?)
        .await
        .map_err(|p| format!("{p:?}"))?;
    assert_eq!(
        accepted(&fresh_poll).err(),
        Some(ProblemCode::OperationFinancialHold)
    );
    let view = reminders
        .execute(
            &operator,
            ReadDunningCase {
                case_ref: case_ref.clone(),
                step_no: Some(1),
            },
        )
        .await
        .map_err(|p| format!("{p:?}"))?
        .ok_or("case missing")?;
    assert_eq!(view.case.status, DunningStatus::Exhausted);
    assert_eq!(view.case.revision.get(), 5);
    assert_eq!(view.case.policy_version_ref, upgraded.policy_version_ref);
    for scope in isolation::foreign_scopes(&scope)? {
        let outsider = ExecutionContext::new(context(&scope)?, "collection-ops", true)?;
        assert!(
            reminders
                .execute(
                    &outsider,
                    ReadDunningCase {
                        case_ref: case_ref.clone(),
                        step_no: Some(1)
                    }
                )
                .await
                .map_err(|p| p.title)?
                .is_none()
        );
    }
    let step = view.step.ok_or("step missing")?;
    assert!(step.delivered_at.is_some());
    let expected_id = PrefixedUlid::from_parts("ntf", 0, 0, 6)?;
    assert_eq!(step.message.message_id, expected_id);
    assert_eq!(step.message.outstanding, Money::new(4800, money.currency));
    {
        let deliveries = transport.attempts.lock().map_err(|_| "transport lock")?;
        assert_eq!(deliveries.len(), 2);
        assert_eq!(
            serde_json::to_value(&deliveries[0])?,
            serde_json::to_value(&deliveries[1])?
        );
        assert_eq!(deliveries[0].message_id, expected_id);
        assert_eq!(deliveries[0].recipient_ref, "customer:alpha");
        assert_eq!(deliveries[0].template_ref, "dunning_reminder");
        assert_eq!(deliveries[0].template_revision, "v2");
        assert_eq!(deliveries[0].channel, NotificationChannel::Email);
    }

    let mut tx = store.begin_read(&scope).await?;
    let events: Vec<(String, String)> = sqlx::query_as(
        "SELECT payload::jsonb->>'messageId',payload::jsonb->>'signalKind'
         FROM billium_outbox_event WHERE type='collection.notification.delivered.v1'",
    )
    .fetch_all(tx.conn())
    .await?;
    assert_eq!(
        events,
        vec![(expected_id.to_string(), "customer_action_required".into())]
    );
    let open: i64 = sqlx::query_scalar(
        "SELECT open_minor FROM billium_obligation WHERE obligation_ref='overdue-debt'",
    )
    .fetch_one(tx.conn())
    .await?;
    assert_eq!(open, 4800);
    tx.commit().await?;
    Ok(())
}
