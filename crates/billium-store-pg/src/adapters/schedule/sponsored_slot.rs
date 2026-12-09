use billium_core::{ProblemCode, UtcTimestamp};
use billium_platform::{
    AppliedCommand, BusinessRefusal, FinancialCommand, FinancialOperation, JsonObject,
    valid_reference,
};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_rating::{StrategyId, UsageRevision};
use billium_schedule::{
    BookSponsoredSlot, Component, Occurrence, Purpose, ReadSponsoredSlot, ScheduleCommand,
    SponsoredSlotBooking,
};

use super::super::{
    pricing::load_price,
    query::problem,
    receipt::unavailable,
    receivables::write_error,
    usage::{decode, validate_token_overage},
};
use super::{PgSchedule, check_schedule_ref, event, lock, occurrence, part_id, revision};
use crate::{FinancialContext, TenantScope, TenantTx};

const BOOKED: &str = "schedule.sponsored_slot.booked.v1";
const INVALID: ProblemCode = ProblemCode::ValidationInvalid;

impl CommandBus<ScheduleCommand<BookSponsoredSlot>> for PgSchedule {
    type Context = FinancialContext;
    type Receipt = billium_platform::CommandReceipt;

    fn dispatch<'a>(
        &'a self,
        ctx: &'a FinancialContext,
        key: &'a str,
        command: ScheduleCommand<BookSponsoredSlot>,
    ) -> PortFuture<'a, Self::Receipt> {
        let handler = Book {
            scope: &ctx.scope,
            at: command.received_at,
        };
        self.dispatch_command(ctx, key, command, handler)
    }
}

struct Book<'a> {
    scope: &'a TenantScope,
    at: UtcTimestamp,
}

impl FinancialOperation<TenantTx> for Book<'_> {
    const KIND: &'static str = "schedule.sponsored_slot.book.v1";
    const MODULES: &'static [&'static str] = &["platform", "usage", "rating", "schedule", "ledger"];

    async fn apply(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
    ) -> Result<AppliedCommand, BusinessRefusal> {
        let input: BookSponsoredSlot = cmd.input().decode()?;
        let usage = input.overage.usage.as_ref().ok_or(INVALID)?;
        if [
            &input.assignment_ref,
            &input.commercial_basis_ref,
            &input.normalization_ref,
        ]
        .into_iter()
        .any(|reference| !valid_reference(reference))
            || input.base.usage.is_some()
            || input.base.no_charge.is_some()
            || input.overage.no_charge.is_some()
            || input.base.schedule_ref == input.overage.schedule_ref
        {
            return Err(INVALID.into());
        }

        lock(tx, self.scope, "sponsored_slot", &input.assignment_ref).await?;
        let mut schedules = [&input.base.schedule_ref, &input.overage.schedule_ref];
        schedules.sort_unstable();
        for reference in schedules {
            check_schedule_ref(reference)?;
            lock(tx, self.scope, "schedule", reference.as_str()).await?;
        }
        let (_, base_revision) = revision::load(
            tx,
            &input.base.schedule_ref,
            Some(input.base.schedule_revision),
        )
        .await?
        .ok_or(ProblemCode::ReferenceUnknown)?;
        let (_, overage_revision) = revision::load(
            tx,
            &input.overage.schedule_ref,
            Some(input.overage.schedule_revision),
        )
        .await?
        .ok_or(ProblemCode::ReferenceUnknown)?;
        let base_component = &base_revision.terms.component;
        let overage_component = &overage_revision.terms.component;
        let period = occurrence::resolve_period(tx, &input.base, &base_revision)
            .await?
            .service_period;
        if period
            != occurrence::resolve_period(tx, &input.overage, &overage_revision)
                .await?
                .service_period
            || base_revision.terms.purpose != Purpose::RecurringCharge
            || overage_revision.terms.purpose != Purpose::UsageSettlement
            || base_component.billing_account_ref == overage_component.billing_account_ref
            || base_component.customer_ref == overage_component.customer_ref
        {
            return Err(INVALID.into());
        }

        let existing: Option<(String, String)> = sqlx::query_as(
            "SELECT input_digest,body FROM billium_sponsored_slot
             WHERE assignment_ref=$1 AND period_start=$2::text::timestamptz",
        )
        .bind(&input.assignment_ref)
        .bind(period.start.to_string())
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?;
        if let Some((digest, body)) = existing {
            if digest != cmd.digest() {
                return Err(ProblemCode::IdempotencyConflict.into());
            }
            return Ok(AppliedCommand {
                class: BOOKED.into(),
                body: decode(&body)?,
                events: Vec::new(),
            });
        }

        let mut components = [
            &base_component.component_ref,
            &overage_component.component_ref,
        ];
        components.sort_unstable();
        for reference in components {
            lock(tx, self.scope, "component", reference).await?;
        }
        let price = load_price(tx, &overage_component.price)
            .await?
            .ok_or(ProblemCode::ReferenceUnknown)?;
        if price.unit != "token"
            || (price.terms.strategy_id(), price.strategy_version) != (StrategyId::PerUnit, 2)
        {
            return Err(INVALID.into());
        }
        validate_token_overage(
            tx,
            usage,
            overage_component,
            period,
            (&input.commercial_basis_ref, &input.normalization_ref),
        )
        .await?;

        let (base, mut applied) =
            occurrence::ensure_part(tx, self.scope, cmd, self.at, input.base, 0).await?;
        let (overage, supplemental) =
            occurrence::ensure_part(tx, self.scope, cmd, self.at, input.overage, 1).await?;
        if applied.events.is_empty() || supplemental.events.is_empty() {
            return Err(ProblemCode::IdempotencyConflict.into());
        }
        if base.gross.currency != overage.gross.currency
            || base.gross.minor <= 0
            || overage.gross.minor <= 0
        {
            return Err(INVALID.into());
        }

        let booking = SponsoredSlotBooking {
            id: part_id(cmd, "slt", 0, self.at)?,
            assignment_ref: input.assignment_ref,
            assignment_revision: input.assignment_revision,
            base,
            overage,
        };
        let body = JsonObject::encode(&booking)?;
        sqlx::query(
            "INSERT INTO billium_sponsored_slot
             (id,assignment_ref,period_start,base_occurrence_ref,overage_occurrence_ref,
              commercial_basis_ref,normalization_ref,receipt_id,input_digest,body)
             VALUES ($1,$2,$3::text::timestamptz,$4,$5,$6,$7,$8,$9,$10)",
        )
        .bind(booking.id.as_str())
        .bind(&booking.assignment_ref)
        .bind(period.start.to_string())
        .bind(&booking.base.occurrence_ref)
        .bind(&booking.overage.occurrence_ref)
        .bind(&input.commercial_basis_ref)
        .bind(&input.normalization_ref)
        .bind(cmd.id().as_str())
        .bind(cmd.digest())
        .bind(body.canonical()?)
        .execute(tx.conn())
        .await
        .map_err(write_error)?;

        applied.events.extend(supplemental.events);
        applied
            .events
            .push(event(cmd, self.at, 6, BOOKED, body.clone())?);
        Ok(AppliedCommand {
            class: BOOKED.into(),
            body,
            events: applied.events,
        })
    }

    async fn project(
        &self,
        _: &mut TenantTx,
        _: &FinancialCommand,
        _: &AppliedCommand,
    ) -> Result<(), ProblemCode> {
        // Both ledger obligations and their source evidence are written by the booking participants.
        Ok(())
    }
}

pub(super) async fn validate_correction(
    tx: &mut TenantTx,
    occurrence: &Occurrence,
    usage: &UsageRevision,
) -> Result<Option<Component>, ProblemCode> {
    let source: Option<(String, String)> = sqlx::query_as(
        "SELECT commercial_basis_ref,normalization_ref FROM billium_sponsored_slot
         WHERE overage_occurrence_ref=$1",
    )
    .bind(&occurrence.occurrence_ref)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    let Some((basis, normalization)) = source else {
        return Ok(None);
    };
    let (_, original) = revision::load(
        tx,
        &occurrence.schedule_ref,
        Some(occurrence.schedule_revision),
    )
    .await?
    .ok_or(ProblemCode::LookupUnavailable)?;
    let component = original.terms.component;
    validate_token_overage(
        tx,
        usage,
        &component,
        occurrence.period.service_period,
        (&basis, &normalization),
    )
    .await?;
    Ok(Some(component))
}

impl SemanticQuery<ReadSponsoredSlot> for PgSchedule {
    type Context = TenantScope;
    type Output = Option<SponsoredSlotBooking>;

    fn execute<'a>(
        &'a self,
        scope: &'a TenantScope,
        request: ReadSponsoredSlot,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.store.begin_read(scope).await.map_err(problem)?;
            let body: Option<String> =
                sqlx::query_scalar("SELECT body FROM billium_sponsored_slot WHERE id=$1")
                    .bind(request.0.as_str())
                    .fetch_optional(tx.conn())
                    .await
                    .map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(body.as_deref().map(decode).transpose()?)
        })
    }
}
