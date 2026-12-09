use billium_core::{DecimalId, PrefixedUlid, ProblemCode, UtcTimestamp};
use billium_platform::{AppliedCommand, FinancialCommand, JsonObject};
use billium_schedule::{
    Amendment, ApplyScheduleRevision, Occurrence, PeriodQuote, ScheduleTerms, compare_revision,
    quote,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::super::{control_receipt::with_prefix, receipt::unavailable, usage::decode};
use super::{check_schedule_ref, event, lock};
use crate::{TenantScope, TenantTx};

#[derive(Deserialize, Serialize)]
pub(super) struct Revision {
    pub(super) terms: ScheduleTerms,
    pub(super) quote: PeriodQuote,
}

pub(super) async fn load(
    tx: &mut TenantTx,
    schedule: &PrefixedUlid,
    revision: Option<DecimalId>,
) -> Result<Option<(i64, Revision)>, ProblemCode> {
    let row: Option<(i64, String)> = sqlx::query_as(
        "SELECT revision, body FROM billium_schedule_revision
         WHERE schedule_ref=$1 AND ($2::bigint IS NULL OR revision=$2)
         ORDER BY revision DESC LIMIT 1",
    )
    .bind(schedule.as_str())
    .bind(revision.map(DecimalId::get))
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    row.map(|(revision, body)| Ok((revision, decode(&body)?)))
        .transpose()
}

pub(super) async fn apply(
    tx: &mut TenantTx,
    scope: &TenantScope,
    cmd: &FinancialCommand,
    at: UtcTimestamp,
) -> Result<AppliedCommand, ProblemCode> {
    let input: ApplyScheduleRevision = cmd.input().decode()?;
    check_schedule_ref(&input.schedule_ref)?;
    lock(tx, scope, "schedule", input.schedule_ref.as_str()).await?;
    let current = load(tx, &input.schedule_ref, None).await?;
    let head = current.as_ref().map(|(number, _)| *number);
    if head != input.expected_revision.map(DecimalId::get)
        || current.as_ref().is_some_and(|(_, prior)| {
            prior.terms.component.component_ref != input.terms.component.component_ref
                || prior.terms.component.agreement_ref != input.terms.component.agreement_ref
                || prior.terms.purpose != input.terms.purpose
        })
    {
        return Err(ProblemCode::IdempotencyConflict);
    }
    let next = head
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(ProblemCode::ValidationInvalid)?;
    let number = DecimalId::new(next).map_err(|_| ProblemCode::ValidationInvalid)?;
    let quote = quote(&input.terms, input.quote_ordinal)?;
    if quote.digest != input.quote_digest {
        return Err(ProblemCode::IdempotencyConflict);
    }

    let revision = Revision {
        terms: input.terms,
        quote,
    };
    let revision_id = with_prefix(cmd.id(), "rev")?;
    sqlx::query(
        "INSERT INTO billium_schedule_revision (id,schedule_ref,revision,receipt_id,body)
         VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(revision_id.as_str())
    .bind(input.schedule_ref.as_str())
    .bind(next)
    .bind(cmd.id().as_str())
    .bind(JsonObject::encode(&revision)?.canonical()?)
    .execute(tx.conn())
    .await
    .map_err(unavailable)?;

    if current.is_some() {
        append_amendments(tx, &input.schedule_ref, &revision, number, cmd).await?;
    }
    let body = JsonObject::encode(&json!({
        "scheduleRef": input.schedule_ref,
        "scheduleRevision": number,
        "quote": revision.quote,
    }))?;
    Ok(AppliedCommand {
        class: "schedule.revision.applied".into(),
        events: vec![event(
            cmd,
            at,
            0,
            "schedule.revision.applied.v1",
            body.clone(),
        )?],
        body,
    })
}

async fn append_amendments(
    tx: &mut TenantTx,
    schedule: &PrefixedUlid,
    proposed: &Revision,
    number: DecimalId,
    cmd: &FinancialCommand,
) -> Result<(), ProblemCode> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT o.body,r.body
           FROM billium_schedule_occurrence o
           JOIN billium_schedule_revision r ON r.id=o.revision_id
          WHERE o.schedule_ref=$1",
    )
    .bind(schedule.as_str())
    .fetch_all(tx.conn())
    .await
    .map_err(unavailable)?;
    for (occurrence, revision) in rows {
        let occurrence: Occurrence = decode(&occurrence)?;
        let original: Revision = decode(&revision)?;
        let amendment = Amendment {
            schedule_revision: number,
            kind: compare_revision(&original.terms, &proposed.terms, &occurrence.period),
        };
        sqlx::query(
            "INSERT INTO billium_schedule_occurrence_amendment (occurrence_id,revision,receipt_id,body)
             VALUES ($1,$2,$3,$4)",
        )
        .bind(occurrence.id.as_str())
        .bind(number.get())
        .bind(cmd.id().as_str())
        .bind(JsonObject::encode(&amendment)?.canonical()?)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
    }
    Ok(())
}
