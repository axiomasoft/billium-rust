//! PHP a3910f4 CollectionInterventionTest: one stable message, an ACK and an unchanged debt.

use std::{
    error::Error,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use billium_collection::{
    CollectionNotification, CollectionNotificationPort, DunningAction, DunningPolicy,
    DunningPolicyStep, DunningStatus, NotificationChannel, OpenDunningCase, ReadDunningCase,
    RunDunningStep,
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
#[path = "support/receivables.rs"]
mod ledger_fixture;
mod support;
use ledger_fixture::{accepted, context, id};

#[derive(Default)]
struct Transport(Mutex<Vec<CollectionNotification>>);

impl CollectionNotificationPort<FinancialContext> for Transport {
    fn deliver<'a>(
        &'a self,
        _: &'a FinancialContext,
        message: &'a CollectionNotification,
    ) -> PortFuture<'a, ()> {
        Box::pin(async move {
            self.0
                .lock()
                .map_err(|_| ProblemCode::LookupUnavailable)?
                .push(message.clone());
            Ok(())
        })
    }
}

#[tokio::test]
async fn one_overdue_step_delivers_one_reminder_and_commits_the_ack() -> Result<(), Box<dyn Error>>
{
    let pg = TestPg19::shared()?;
    let started = Instant::now();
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
                    policy_version_ref: published.policy_version_ref,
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
    let result = reminders
        .dispatch(&operator, "due", run(at, 6, 7)?)
        .await
        .map_err(|p| format!("{p:?}"))?;
    accepted(&result)?;
    let replay = reminders
        .dispatch(&operator, "due", run(at, 6, 7)?)
        .await
        .map_err(|p| format!("{p:?}"))?;
    assert!(replay.replayed);
    assert_eq!(result.result, replay.result);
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
    assert_eq!(view.case.revision.get(), 2);
    let step = view.step.ok_or("step missing")?;
    assert!(step.delivered_at.is_some());
    let expected_id = PrefixedUlid::from_parts("ntf", 0, 0, 6)?;
    assert_eq!(step.message.message_id, expected_id);
    assert_eq!(step.message.outstanding, money);
    {
        let deliveries = transport.0.lock().map_err(|_| "transport lock")?;
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].message_id, expected_id);
        assert_eq!(deliveries[0].recipient_ref, "customer:alpha");
        assert_eq!(deliveries[0].template_ref, "dunning_reminder");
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
    assert_eq!(open, 5000);
    tx.commit().await?;
    assert!(started.elapsed() < Duration::from_secs(5));
    Ok(())
}
