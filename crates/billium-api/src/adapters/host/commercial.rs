use std::sync::Arc;

use axum::Router;
use billium_core::{PrefixedUlid, ProblemCode};
use billium_ports::{CommandBus, SemanticQuery};
use billium_rating::{
    BookRating, BookRatingInput, CommitmentBasis, Decimal, PriceKey, PriceVersion, PricingInput,
    PublishPrice, QuotePrice, ReadPrice, ReplayRating,
};
use billium_schedule::{
    ApplyScheduleRevision, BookSponsoredSlot, CorrectOccurrenceUsage, EnsureOccurrence,
    QuotePeriod, ReadOccurrence, ReadOccurrenceCorrections, ReadSponsoredSlot, ScheduleCommand,
    ScheduleTerms,
};
use billium_store_pg::{PgPricing, PgSchedule};
use serde::Deserialize;
use serde_json::Value;

use super::{CommandRequest, LedgerHost, Outcome, decode, identity, mount, receipt, response};

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
enum Command {
    PublishPrice(PriceVersion),
    BookRating(BookRatingInput),
    ApplyScheduleRevision(ApplyScheduleRevision),
    EnsureOccurrence(Box<EnsureOccurrence>),
    CorrectOccurrenceUsage(CorrectOccurrenceUsage),
    BookSponsoredSlot(Box<BookSponsoredSlot>),
}

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
enum Query {
    ReadPrice(PriceKey),
    QuotePrice { key: PriceKey, input: QuoteInput },
    ReplayRating(PrefixedUlid),
    QuotePeriod { terms: ScheduleTerms, ordinal: u32 },
    ReadOccurrence(String),
    ReadOccurrenceCorrections(String),
    ReadSponsoredSlot(PrefixedUlid),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QuoteInput {
    quantity: Option<Decimal>,
    commitment_basis: Option<CommitmentBasis>,
}

pub(super) fn routes(router: Router<Arc<LedgerHost>>) -> Router<Arc<LedgerHost>> {
    let router = mount(
        router,
        "/billium/v1/sellers/{sellerRef}/commercial-commands",
        "commercial.command.v1",
        true,
        |host, body| Box::pin(async move { command(host, body).await }),
    );
    mount(
        router,
        "/billium/v1/sellers/{sellerRef}/commercial-queries",
        "commercial.query.v1",
        false,
        |host, body| Box::pin(async move { query(host, body).await }),
    )
}

async fn command(host: &LedgerHost, body: Value) -> Outcome {
    let CommandRequest {
        command_key,
        command,
    } = decode(body)?;
    let (id, received_at) = identity()?;
    let ctx = &host.context.financial;
    let pricing = PgPricing::new(host.store.clone());
    let schedule = PgSchedule::new(host.store.clone());
    macro_rules! schedule {
        ($input:expr) => {
            schedule
                .dispatch(
                    ctx,
                    &command_key,
                    ScheduleCommand {
                        id,
                        received_at,
                        input: $input,
                    },
                )
                .await?
        };
    }
    let result = match command {
        Command::PublishPrice(price) => {
            pricing
                .dispatch(
                    &ctx.scope,
                    &command_key,
                    PublishPrice {
                        id,
                        received_at,
                        price,
                    },
                )
                .await?
        }
        Command::BookRating(input) => {
            pricing
                .dispatch(
                    &ctx.scope,
                    &command_key,
                    BookRating {
                        id,
                        received_at,
                        input,
                    },
                )
                .await?
        }
        Command::ApplyScheduleRevision(input) => schedule!(input),
        Command::EnsureOccurrence(input) => schedule!(*input),
        Command::CorrectOccurrenceUsage(input) => schedule!(input),
        Command::BookSponsoredSlot(input) => schedule!(*input),
    };
    receipt(host, result)
}

async fn query(host: &LedgerHost, mut body: Value) -> Outcome {
    let scope = &host.context.financial.scope;
    let pricing = PgPricing::new(host.store.clone());
    let schedule = PgSchedule::new(host.store.clone());
    let schema = "commercial.result.v1";
    match decode(body["query"].take())? {
        Query::ReadPrice(key) => response(
            host,
            schema,
            pricing
                .execute(scope, ReadPrice { key })
                .await?
                .ok_or(ProblemCode::ReferenceUnknown)?,
        ),
        Query::QuotePrice { key, input } => response(
            host,
            schema,
            pricing
                .execute(
                    scope,
                    QuotePrice {
                        key,
                        input: PricingInput {
                            quantity: input.quantity,
                            commitment_basis: input.commitment_basis,
                        },
                    },
                )
                .await?
                .ok_or(ProblemCode::ReferenceUnknown)?,
        ),
        Query::ReplayRating(run_ref) => response(
            host,
            schema,
            pricing
                .execute(scope, ReplayRating { run_ref })
                .await?
                .ok_or(ProblemCode::ReferenceUnknown)?,
        ),
        Query::QuotePeriod { terms, ordinal } => response(
            host,
            schema,
            schedule
                .execute(scope, QuotePeriod { terms, ordinal })
                .await?,
        ),
        Query::ReadOccurrence(reference) => response(
            host,
            schema,
            schedule
                .execute(scope, ReadOccurrence(reference))
                .await?
                .ok_or(ProblemCode::ReferenceUnknown)?,
        ),
        Query::ReadOccurrenceCorrections(reference) => response(
            host,
            schema,
            schedule
                .execute(scope, ReadOccurrenceCorrections(reference))
                .await?,
        ),
        Query::ReadSponsoredSlot(reference) => response(
            host,
            schema,
            schedule
                .execute(scope, ReadSponsoredSlot(reference))
                .await?
                .ok_or(ProblemCode::ReferenceUnknown)?,
        ),
    }
}
