use super::*;

pub(super) fn submission(
    n: u64,
    fact_id: &str,
    quantity: &str,
) -> Result<SubmitUsage, Box<dyn Error>> {
    let mut fact: serde_json::Value = serde_json::from_slice(FACT)?;
    fact["factId"] = fact_id.into();
    fact["value"]["quantity"] = quantity.into();
    fact["receivedAt"] = NOW.into();
    fact["digest"] = digest(&fact, "digest")?.into();
    Ok(SubmitUsage {
        id: ledger::id(n)?,
        received_at: NOW.parse()?,
        original: serde_json::to_vec(&fact)?,
    })
}

pub(super) async fn book(
    pricing: &PgPricing,
    schedule: &PgSchedule,
    ctx: &billium_store_pg::FinancialContext,
    fact: billium_usage::FactV2,
    original_pin: UsageRevision,
) -> Result<(billium_rating::PriceVersion, Occurrence), Box<dyn Error>> {
    let mut price = rating::version(PriceTerms::TieredGraduated {
        tiers: vec![
            Tier {
                lower: "0".parse()?,
                upper: Some("100".parse()?),
                unit_price: "1".parse()?,
                flat_fee: "0".parse()?,
            },
            Tier {
                lower: "100".parse()?,
                upper: None,
                unit_price: "0.8".parse()?,
                flat_fee: "0".parse()?,
            },
        ],
    })?;
    price.quantity_rules.scale = 9;
    pricing
        .dispatch(
            &ctx.scope,
            "price",
            PublishPrice {
                id: ledger::id(5)?,
                received_at: NOW.parse()?,
                price: price.clone(),
            },
        )
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;

    let terms = ScheduleTerms {
        component: Component {
            component_ref: fact.attribution.component_ref,
            agreement_ref: fact.attribution.agreement_ref,
            customer_ref: fact.attribution.customer_ref,
            billing_account_ref: fact.attribution.billing_account_ref,
            price: price.key.clone(),
        },
        purpose: Purpose::UsageSettlement,
        calendar: Calendar {
            anchor_local: "2026-10-01T00:00:00".parse()?,
            timezone: "Etc/UTC".into(),
            frequency: Frequency::Month,
            interval_count: 1,
            end_of_month: false,
            dst_fold_policy: FoldPolicy::EarlierOffset,
            dst_gap_policy: GapPolicy::ShiftForward,
            cutoff_seconds: 0,
        },
    };
    let quote = schedule
        .execute(
            &ctx.scope,
            QuotePeriod {
                terms: terms.clone(),
                ordinal: 0,
            },
        )
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    let schedule_ref = PrefixedUlid::from_parts("sch", 0, 0, 6)?;
    let registered = schedule
        .dispatch(
            ctx,
            "register",
            command(
                6,
                ApplyScheduleRevision {
                    schedule_ref: schedule_ref.clone(),
                    expected_revision: None,
                    terms,
                    quote_ordinal: 0,
                    quote_digest: quote.digest,
                },
            )?,
        )
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    ledger::accepted(&registered)?;

    let mut tax = rating::tax()?;
    tax.mode = TaxMode::NoneDeclared;
    tax.rate = "0".parse()?;
    tax.no_tax_reason = Some("test-exempt".into());
    #[derive(Deserialize)]
    struct Ensured {
        occurrence: Occurrence,
    }
    let booked = schedule
        .dispatch(
            ctx,
            "book",
            command(
                7,
                EnsureOccurrence {
                    schedule_ref,
                    schedule_revision: DecimalId::new(1)?,
                    ordinal: 0,
                    tax,
                    rounding_stage: RoundingStage::AfterTax,
                    usage: Some(original_pin),
                    commitment_basis: None,
                    due_policy: None,
                    no_charge: None,
                },
            )?,
        )
        .await
        .map_err(|p| format!("{}: {p:?}", line!()))?;
    let Ensured { occurrence } = ledger::accepted(&booked)?.decode()?;
    Ok((price, occurrence))
}

pub(super) fn check_frozen_tax(input: &CorrectOccurrenceUsage) -> Result<(), Box<dyn Error>> {
    let mut wire = serde_json::to_value(input)?;
    wire["tax"] = serde_json::to_value(rating::tax()?)?;
    assert!(serde_json::from_value::<CorrectOccurrenceUsage>(wire).is_err());
    Ok(())
}

pub(super) async fn revise(
    usage: &PgUsage<Host>,
    ctx: &UsageContext,
    previous: &[u8],
    n: u64,
    quantity: &str,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut fact: serde_json::Value = serde_json::from_slice(previous)?;
    let revision = fact["revision"].as_u64().ok_or("missing revision")?;
    fact["correction"] = serde_json::json!({"correctionRef":format!("return-{n}"),"supersedesRevision":revision,"originalFactDigest":fact["digest"]});
    fact["revision"] = (revision + 1).into();
    fact["value"]["quantity"] = quantity.into();
    fact["digest"] = digest(&fact, "digest")?.into();
    let original = serde_json::to_vec(&fact)?;
    let command = SubmitUsage {
        id: ledger::id(n)?,
        received_at: NOW.parse()?,
        original: original.clone(),
    };
    usage
        .dispatch(ctx, "", command)
        .await
        .map_err(|p| p.title)?;
    Ok(original)
}

pub(super) async fn balances(
    finance: &financial::Ledger,
) -> Result<[(i64, i64); 2], Box<dyn Error>> {
    let mut balances = [(0, 0); 2];
    for (row, reference) in balances.iter_mut().zip(["original", "supplemental"]) {
        let invoice = finance
            .store
            .execute(
                &finance.ctx.scope,
                billium_ledger::ReadInvoice {
                    account: "original-account".into(),
                    reference: reference.into(),
                },
            )
            .await
            .map_err(|p| p.title)?;
        *row = (invoice.total.minor, invoice.open.minor);
    }
    Ok(balances)
}

pub(super) async fn check_split(
    finance: &financial::Ledger,
    schedule: &PgSchedule,
    prior: &OccurrenceCorrection,
    usage: UsageRevision,
) -> Result<(), Box<dyn Error>> {
    use billium_ledger::CreditNoteMode::{OpenOnly, ReverseAllocations};
    // The full period falls from 14000 to 2000. Neither issued line can fund 12000.
    for (n, mode) in [(44, OpenOnly), (45, ReverseAllocations)] {
        let input = CorrectOccurrenceUsage {
            occurrence_ref: prior.occurrence_ref.clone(),
            expected_basis_ref: prior.corrected_basis_ref.clone(),
            usage: usage.clone(),
            credit_mode: Some(mode),
        };
        let result = schedule
            .dispatch(&finance.ctx, &format!("split-{n}"), command(n, input)?)
            .await;
        let refusal = result.map_err(|p| p.title)?;
        assert_eq!(
            ledger::accepted(&refusal).err(),
            Some(ProblemCode::AllocationExceedsOpen)
        );
        assert_eq!(balances(finance).await?, [(10000, 10000), (4000, 4000)]);
        let history = schedule
            .execute(
                &finance.ctx.scope,
                ReadOccurrenceCorrections(prior.occurrence_ref.clone()),
            )
            .await
            .map_err(|p| p.title)?;
        assert_eq!(history.as_slice(), std::slice::from_ref(prior));
    }
    Ok(())
}
