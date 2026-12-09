mod capabilities;
mod correction;
mod occurrence;
mod revision;
mod sponsored_slot;

use billium_core::{PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::{
    AppliedCommand, BusinessRefusal, CommandReceipt, FinancialCommand, FinancialOperation,
    JsonObject, OutboxEvent,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_schedule::{
    Amendment, ApplyScheduleRevision, CorrectOccurrenceUsage, EnsureOccurrence, Occurrence,
    OccurrenceCorrection, PeriodQuote, QuotePeriod, ReadOccurrence, ReadOccurrenceCorrections,
    ScheduleCommand, quote,
};
use serde::Serialize;

use super::{
    control_receipt::prepare, publication::checked_destinations, query::problem,
    receipt::unavailable, receivables::part_id,
};
use crate::{FinancialContext, PgFinancialRunner, PgStore, TenantScope, TenantTx};

/// Production schedule command and semantic-query adapters.
pub struct PgSchedule {
    store: PgStore,
    destinations: Vec<String>,
}

impl PgSchedule {
    /// Bind schedule operations to the installed financial store.
    pub fn new(store: PgStore) -> Self {
        Self {
            store,
            destinations: Vec::new(),
        }
    }

    /// Set relay destinations shared by the root and its rating and ledger participants.
    pub fn with_event_destinations(
        mut self,
        destinations: Vec<String>,
    ) -> Result<Self, ProblemCode> {
        self.destinations = checked_destinations(destinations)?;
        Ok(self)
    }

    fn dispatch_command<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        key: &'a str,
        command: ScheduleCommand<impl Serialize + Send + 'a>,
        handler: impl FinancialOperation<TenantTx> + 'a,
    ) -> PortFuture<'a, CommandReceipt> {
        Box::pin(async move {
            let (command, key) =
                prepare(command.id, &[&ctx.scope.installation], key, &command.input)?;
            PgFinancialRunner::new(self.store.clone(), handler)
                .with_event_destinations(self.destinations.clone())?
                .dispatch(ctx, &key, command)
                .await
        })
    }
}

impl CommandBus<ScheduleCommand<ApplyScheduleRevision>> for PgSchedule {
    type Context = FinancialContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        key: &'a str,
        command: ScheduleCommand<ApplyScheduleRevision>,
    ) -> PortFuture<'a, Self::Receipt> {
        let handler = ApplyRevision {
            scope: &ctx.scope,
            at: command.received_at,
        };
        self.dispatch_command(ctx, key, command, handler)
    }
}

impl CommandBus<ScheduleCommand<EnsureOccurrence>> for PgSchedule {
    type Context = FinancialContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        key: &'a str,
        command: ScheduleCommand<EnsureOccurrence>,
    ) -> PortFuture<'a, Self::Receipt> {
        let handler = Ensure {
            scope: &ctx.scope,
            at: command.received_at,
        };
        self.dispatch_command(ctx, key, command, handler)
    }
}

impl CommandBus<ScheduleCommand<CorrectOccurrenceUsage>> for PgSchedule {
    type Context = FinancialContext;
    type Receipt = CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        key: &'a str,
        command: ScheduleCommand<CorrectOccurrenceUsage>,
    ) -> PortFuture<'a, Self::Receipt> {
        let handler = CorrectUsage {
            scope: &ctx.scope,
            at: command.received_at,
        };
        self.dispatch_command(ctx, key, command, handler)
    }
}

struct CorrectUsage<'a> {
    scope: &'a TenantScope,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for CorrectUsage<'_> {
    const KIND: &'static str = "rating.correct.v1";
    const MODULES: &'static [&'static str] = &["platform", "rating", "schedule", "usage"];

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        Ok(correction::apply(tx, self.scope, cmd, self.at).await?)
    }

    async fn project(
        &self,
        _: &mut TenantTx,
        _: &FinancialCommand,
        _: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        // Ledger mutations persist their source evidence within the root body.
        Ok(())
    }
}

impl SemanticQuery<ReadOccurrenceCorrections> for PgSchedule {
    type Context = TenantScope;
    type Output = Vec<OccurrenceCorrection>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        request: ReadOccurrenceCorrections,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let history = correction::read(&mut tx, &request.0).await?;
            tx.commit().await.map_err(problem)?;
            Ok(history)
        })
    }
}

struct ApplyRevision<'a> {
    scope: &'a TenantScope,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for ApplyRevision<'_> {
    const KIND: &'static str = "schedule.revision.apply.v1";
    const MODULES: &'static [&'static str] = &["platform", "rating", "schedule"];

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        Ok(revision::apply(tx, self.scope, cmd, self.at).await?)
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

struct Ensure<'a> {
    scope: &'a TenantScope,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for Ensure<'_> {
    const KIND: &'static str = "occurrence.ensure.v2";
    const MODULES: &'static [&'static str] = &["platform", "rating", "schedule", "ledger"];

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        occurrence::ensure(tx, self.scope, cmd, self.at).await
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

impl SemanticQuery<QuotePeriod> for PgSchedule {
    type Context = TenantScope;
    type Output = PeriodQuote;

    fn execute<'a>(
        &'a self,
        _: &'a TenantScope,
        request: QuotePeriod,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move { Ok(quote(&request.terms, request.ordinal)?) })
    }
}

impl SemanticQuery<ReadOccurrence> for PgSchedule {
    type Context = TenantScope;
    type Output = Option<(Occurrence, Vec<Amendment>)>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        request: ReadOccurrence,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let found = occurrence::read(&mut tx, &request.0).await?;
            tx.commit().await.map_err(problem)?;
            Ok(found)
        })
    }
}

async fn lock(
    tx: &mut TenantTx,
    scope: &TenantScope,
    discriminator: &str,
    reference: &str,
) -> Result<(), ProblemCode> {
    let key = serde_json::to_string(&(scope.parts(), discriminator, reference))
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 4205))")
        .bind(key)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
    Ok(())
}

fn event(
    cmd: &FinancialCommand,
    at: UtcTimestamp,
    part: i32,
    topic: &str,
    payload: JsonObject,
) -> Result<OutboxEvent, ProblemCode> {
    Ok(OutboxEvent {
        id: part_id(cmd, "evt", part, at)?,
        topic: topic.into(),
        occurred_at: at,
        payload,
    })
}

fn check_schedule_ref(schedule_ref: &PrefixedUlid) -> Result<(), ProblemCode> {
    if schedule_ref.prefix() != "sch" {
        return Err(ProblemCode::ValidationInvalid);
    }
    Ok(())
}
