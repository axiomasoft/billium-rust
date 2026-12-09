use billium_core::{ProblemCode, UtcTimestamp};
use billium_ledger::RecordObligation;
use billium_platform::{
    AppliedCommand, BusinessRefusal, FinancialCommand, JsonObject, OperationClass, OutboxEvent,
};
use billium_rating::{
    BookRatingInput, ProrationPolicy, RatingComponent, RatingOccurrence, RatingRun,
};
use billium_schedule::{
    Amendment, EnsureOccurrence, NoChargeApproval, Occurrence, OccurrenceOutcome, PeriodQuote,
    Purpose, ScheduleTerms, occurrence_ref, quote, validate_outcome,
};
use billium_usage::digest;
use serde_json::json;

use super::super::{
    financial_runner::admit_modules,
    rating::{BookingIdentity, FROZEN, book_in_tx, booking_body},
    receipt::unavailable,
    receivables::record_occurrence_obligation,
    usage::decode,
};
use super::{check_schedule_ref, event, lock, part_id, revision};
use crate::{TenantScope, TenantTx};

const ENSURED: &str = "schedule.occurrence.ensured.v1";
const NO_CHARGE: &str = "occurrence.no_charge.v1";

pub(super) async fn ensure(
    tx: &mut TenantTx,
    scope: &TenantScope,
    cmd: &FinancialCommand,
    at: UtcTimestamp,
) -> Result<AppliedCommand, BusinessRefusal> {
    let input = cmd.input().decode()?;
    Ok(ensure_part(tx, scope, cmd, at, input, 0).await?.1)
}

pub(super) async fn ensure_part(
    tx: &mut TenantTx,
    scope: &TenantScope,
    cmd: &FinancialCommand,
    at: UtcTimestamp,
    input: EnsureOccurrence,
    part: i16,
) -> Result<(Occurrence, AppliedCommand), BusinessRefusal> {
    let event_offset = i32::from(part) * 3;
    check_schedule_ref(&input.schedule_ref)?;
    lock(tx, scope, "schedule", input.schedule_ref.as_str()).await?;
    let (_, version) = revision::load(tx, &input.schedule_ref, Some(input.schedule_revision))
        .await?
        .ok_or(ProblemCode::ReferenceUnknown)?;
    let period = resolve_period(tx, &input, &version).await?;
    let terms = version.terms;
    let component = &terms.component;
    let (_, _, seller, environment) = scope.parts();
    let reference = occurrence_ref(
        seller,
        environment,
        &component.component_ref,
        terms.purpose,
        period.service_period,
    )?;
    lock(tx, scope, "component", &component.component_ref).await?;

    let inputs_digest = digest(
        &(
            component,
            &input.tax,
            input.rounding_stage,
            &input.usage,
            &input.commitment_basis,
            &input.due_policy,
            &input.no_charge,
        ),
        "digest",
    )?;
    if let Some((original_digest, original)) = existing(tx, &reference).await? {
        if original_digest != inputs_digest {
            return Err(conflict("billium.occurrence.inputs_changed"));
        }
        let replay = applied(&original, &original_digest, false, Vec::new())?;
        return Ok((original, replay));
    }

    let current: Option<i64> = sqlx::query_scalar(
        "SELECT max(revision) FROM billium_schedule_revision WHERE schedule_ref=$1",
    )
    .bind(input.schedule_ref.as_str())
    .fetch_one(tx.conn())
    .await
    .map_err(unavailable)?;
    if current != Some(input.schedule_revision.get()) {
        return Err(conflict("billium.schedule.revision_stale"));
    }
    if overlaps(tx, &terms, &period).await? {
        return Err(conflict("billium.occurrence.overlap"));
    }
    if (terms.purpose == Purpose::UsageSettlement) != input.usage.is_some() {
        return Err(ProblemCode::ValidationInvalid.into());
    }
    if input.usage.is_some() {
        admit_modules(tx, &["usage"], OperationClass::NewIntent).await?;
    }

    let (run, created) = book(
        tx,
        scope,
        &terms,
        &input,
        &period,
        &reference,
        &inputs_digest,
        BookingIdentity {
            receipt_id: cmd.id(),
            part,
            run_ref: part_id(cmd, "rat", i32::from(part), at)?,
        },
    )
    .await?;
    validate_outcome(&run, input.no_charge.as_ref())?;
    let mut publications = Vec::new();
    if created {
        publications.push(event(cmd, at, event_offset, FROZEN, booking_body(&run)?)?);
    }
    let price_version_ref = price_version_ref(tx, &run).await?;
    let (outcome, no_charge_receipt) = if let Some(approval) = input.no_charge {
        let (body, digest) = no_charge(cmd, &run, &approval, &price_version_ref)?;
        publications.push(event(cmd, at, event_offset + 1, NO_CHARGE, body.clone())?);
        (
            OccurrenceOutcome::NoCharge { digest },
            Some(body.canonical()?),
        )
    } else {
        let obligation_ref = part_id(cmd, "obl", i32::from(part), at)?;
        let obligation = RecordObligation {
            obligation_ref: obligation_ref.to_string(),
            billing_account_ref: component.billing_account_ref.clone(),
            basis_ref: format!("rating:{}", run.run_ref),
            customer_ref: component.customer_ref.clone(),
            component_ref: component.component_ref.clone(),
            terms_digest: inputs_digest.clone(),
            price_version_ref: Some(price_version_ref),
            tax_snapshot_ref: Some(input.tax.snapshot_ref),
            money: run.result.totals.gross,
            due_policy: input.due_policy,
        };
        publications
            .push(record_occurrence_obligation(tx, cmd, obligation, at, event_offset + 1).await?);
        (OccurrenceOutcome::Obligated { obligation_ref }, None)
    };
    let occurrence = Occurrence {
        id: part_id(cmd, "occ", i32::from(part), at)?,
        occurrence_ref: reference.clone(),
        schedule_ref: input.schedule_ref,
        schedule_revision: input.schedule_revision,
        period,
        period_ref: reference,
        rated_basis_ref: run.run_ref,
        gross: run.result.totals.gross,
        outcome,
    };
    insert(
        tx,
        cmd,
        &terms,
        &occurrence,
        &inputs_digest,
        no_charge_receipt,
        part,
    )
    .await?;
    let mut result = applied(&occurrence, &inputs_digest, true, publications)?;
    result.events.push(event(
        cmd,
        at,
        event_offset + 2,
        ENSURED,
        result.body.clone(),
    )?);
    Ok((occurrence, result))
}

fn conflict(detail: &str) -> BusinessRefusal {
    BusinessRefusal {
        problem: ProblemCode::IdempotencyConflict,
        detail: detail.into(),
    }
}

fn applied(
    occurrence: &Occurrence,
    inputs_digest: &str,
    created: bool,
    events: Vec<OutboxEvent>,
) -> Result<AppliedCommand, ProblemCode> {
    Ok(AppliedCommand {
        class: "schedule.occurrence.ensured".into(),
        body: JsonObject::encode(&json!({
            "occurrence": occurrence, "inputsDigest": inputs_digest, "created": created
        }))?,
        events,
    })
}

pub(super) async fn resolve_period(
    tx: &mut TenantTx,
    input: &EnsureOccurrence,
    revision: &revision::Revision,
) -> Result<PeriodQuote, ProblemCode> {
    if revision.quote.ordinal == input.ordinal {
        return Ok(revision.quote.clone());
    }
    let original: Option<String> = sqlx::query_scalar(
        "SELECT o.body FROM billium_schedule_occurrence o
         JOIN billium_schedule_revision r ON r.id=o.revision_id
         WHERE o.schedule_ref=$1 AND r.revision=$2 AND o.ordinal=$3",
    )
    .bind(input.schedule_ref.as_str())
    .bind(input.schedule_revision.get())
    .bind(i64::from(input.ordinal))
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    match original {
        Some(body) => Ok(decode::<Occurrence>(&body)?.period),
        None => quote(&revision.terms, input.ordinal),
    }
}

pub(super) async fn existing(
    tx: &mut TenantTx,
    reference: &str,
) -> Result<Option<(String, Occurrence)>, ProblemCode> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT inputs_digest,body FROM billium_schedule_occurrence WHERE occurrence_ref=$1",
    )
    .bind(reference)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    row.map(|(digest, body)| Ok((digest, decode(&body)?)))
        .transpose()
}

async fn overlaps(
    tx: &mut TenantTx,
    terms: &ScheduleTerms,
    period: &PeriodQuote,
) -> Result<bool, ProblemCode> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM billium_schedule_occurrence
          WHERE component_ref=$1 AND purpose=$2
            AND period_start < $3::text::timestamptz AND period_end > $4::text::timestamptz)",
    )
    .bind(&terms.component.component_ref)
    .bind(terms.purpose.as_str())
    .bind(period.service_period.end.to_string())
    .bind(period.service_period.start.to_string())
    .fetch_one(tx.conn())
    .await
    .map_err(unavailable)
}

#[expect(
    clippy::too_many_arguments,
    reason = "The rating participant receives the admitted root and immutable schedule inputs"
)]
async fn book(
    tx: &mut TenantTx,
    scope: &TenantScope,
    terms: &ScheduleTerms,
    input: &EnsureOccurrence,
    period: &PeriodQuote,
    reference: &str,
    inputs_digest: &str,
    identity: BookingIdentity<'_>,
) -> Result<(RatingRun, bool), ProblemCode> {
    let component = &terms.component;
    let booking = BookRatingInput {
        occurrence: RatingOccurrence {
            occurrence_ref: reference.into(),
            billing_account_ref: component.billing_account_ref.clone(),
            agreement_ref: component.agreement_ref.clone(),
            agreement_revision: input.schedule_revision,
            period_ref: reference.into(),
            period: period.service_period,
            source_digest: inputs_digest.into(),
            proration: ProrationPolicy::None,
        },
        components: vec![RatingComponent {
            component_ref: component.component_ref.clone(),
            price: component.price.clone(),
            usage: input.usage.clone(),
            tax: input.tax.clone(),
            rounding_stage: input.rounding_stage,
            commitment_basis: input.commitment_basis.clone(),
        }],
    };
    let digest = digest(&booking, "digest")?;
    book_in_tx(tx, scope, booking, identity, &digest).await
}

async fn insert(
    tx: &mut TenantTx,
    cmd: &FinancialCommand,
    terms: &ScheduleTerms,
    occurrence: &Occurrence,
    inputs_digest: &str,
    no_charge_receipt: Option<String>,
    part: i16,
) -> Result<(), ProblemCode> {
    sqlx::query(
        "INSERT INTO billium_schedule_occurrence
          (id,occurrence_ref,schedule_ref,revision_id,component_ref,purpose,ordinal,
           period_start,period_end,inputs_digest,rated_basis_ref,receipt_id,body,no_charge_receipt,booking_part)
         VALUES ($1,$2,$3,(SELECT id FROM billium_schedule_revision WHERE schedule_ref=$3 AND revision=$4),
                 $5,$6,$7,$8::text::timestamptz,$9::text::timestamptz,$10,$11,$12,$13,$14,$15)",
    )
    .bind(occurrence.id.as_str())
    .bind(&occurrence.occurrence_ref)
    .bind(occurrence.schedule_ref.as_str())
    .bind(occurrence.schedule_revision.get())
    .bind(&terms.component.component_ref)
    .bind(terms.purpose.as_str())
    .bind(i64::from(occurrence.period.ordinal))
    .bind(occurrence.period.service_period.start.to_string())
    .bind(occurrence.period.service_period.end.to_string())
    .bind(inputs_digest)
    .bind(occurrence.rated_basis_ref.as_str())
    .bind(cmd.id().as_str())
    .bind(JsonObject::encode(occurrence)?.canonical()?)
    .bind(no_charge_receipt)
    .bind(part)
    .execute(tx.conn())
    .await
    .map_err(unavailable)?;
    Ok(())
}

pub(super) async fn read(
    tx: &mut TenantTx,
    reference: &str,
) -> Result<Option<(Occurrence, Vec<Amendment>)>, ProblemCode> {
    let Some((_, occurrence)) = existing(tx, reference).await? else {
        return Ok(None);
    };
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT body FROM billium_schedule_occurrence_amendment WHERE occurrence_id=$1 ORDER BY revision",
    )
    .bind(occurrence.id.as_str())
    .fetch_all(tx.conn())
    .await
    .map_err(unavailable)?;
    let amendments = rows
        .iter()
        .map(|body| decode(body))
        .collect::<Result<_, _>>()?;
    Ok(Some((occurrence, amendments)))
}

pub(super) async fn price_version_ref(
    tx: &mut TenantTx,
    run: &RatingRun,
) -> Result<String, ProblemCode> {
    let component = run
        .basis
        .components
        .first()
        .ok_or(ProblemCode::LookupUnavailable)?;
    let key = &component.price.key;
    sqlx::query_scalar(
        "SELECT id FROM billium_rating_price_version WHERE price_ref=$1 AND version=$2",
    )
    .bind(&key.price_ref)
    .bind(key.version.get())
    .fetch_one(tx.conn())
    .await
    .map_err(unavailable)
}

fn no_charge(
    cmd: &FinancialCommand,
    run: &RatingRun,
    approval: &NoChargeApproval,
    price_version_ref: &str,
) -> Result<(JsonObject, String), ProblemCode> {
    let component = run
        .basis
        .components
        .first()
        .ok_or(ProblemCode::LookupUnavailable)?;
    let mut payload = json!({
        "schema": NO_CHARGE,
        "receiptRef": cmd.id(),
        "billingOccurrenceRef": run.basis.occurrence.occurrence_ref,
        "ratedBasisRef": run.run_ref,
        "sellerRef": run.basis.seller_ref,
        "periodRef": run.basis.occurrence.period_ref,
        "priceVersionRef": price_version_ref,
        "priceDigest": digest(&component.price, "digest")?,
        "result": "no_charge",
        "reason": approval.reason,
        "approvalRef": approval.approval_ref,
        "approvalDigest": approval.approval_digest,
    });
    let content_digest = digest(&payload, "digest")?;
    payload["digest"] = json!(content_digest);
    Ok((JsonObject::encode(&payload)?, content_digest))
}
