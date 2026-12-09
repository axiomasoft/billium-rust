use billium_core::ProblemCode;
use billium_platform::valid_reference;
use billium_rating::RatingPeriod;
use billium_usage::digest;
use serde::Serialize;

use crate::{AmendmentKind, PeriodQuote, Purpose, ScheduleTerms};

/// Resolve a quote from the pinned calendar and component, without mutating schedule state.
pub fn quote(terms: &ScheduleTerms, ordinal: u32) -> Result<PeriodQuote, ProblemCode> {
    let component = &terms.component;
    if [
        &component.component_ref,
        &component.agreement_ref,
        &component.customer_ref,
        &component.billing_account_ref,
        &component.price.price_ref,
    ]
    .into_iter()
    .any(|reference| !valid_reference(reference))
    {
        return Err(ProblemCode::ValidationInvalid);
    }
    let (service_period, start_boundary, end_boundary, cutoff_at) =
        terms.calendar.resolve(ordinal)?;
    let mut quote = PeriodQuote {
        ordinal,
        service_period,
        start_boundary,
        end_boundary,
        cutoff_at,
        digest: String::new(),
    };
    quote.digest = digest(&(terms, &quote), "digest")?;
    Ok(quote)
}

/// Preserve the donor business identity across revisions, schedules and request keys.
pub fn occurrence_ref(
    seller: &str,
    environment: &str,
    component: &str,
    purpose: Purpose,
    period: RatingPeriod,
) -> Result<String, ProblemCode> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Identity<'a> {
        seller: &'a str,
        environment: &'a str,
        component: &'a str,
        purpose: Purpose,
        start_micros: i64,
        end_micros: i64,
    }
    let digest = digest(
        &Identity {
            seller,
            environment,
            component,
            purpose,
            start_micros: period.start.inner().as_microsecond(),
            end_micros: period.end.inner().as_microsecond(),
        },
        "digest",
    )?;
    Ok(format!("occ_{}", &digest[7..55]))
}

/// Compare a proposed quote to an already booked occurrence without changing its original period.
pub fn compare_revision(
    previous: &ScheduleTerms,
    proposed: &ScheduleTerms,
    original: &PeriodQuote,
) -> AmendmentKind {
    if previous.component == proposed.component
        && quote(proposed, original.ordinal)
            .is_ok_and(|new| new.service_period == original.service_period)
    {
        AmendmentKind::RevisionConfirmed
    } else {
        AmendmentKind::AmendmentRequired
    }
}

/// Check the declared no-charge reason against the amount and frozen inputs.
pub fn validate_outcome(
    run: &billium_rating::RatingRun,
    approval: Option<&crate::NoChargeApproval>,
) -> Result<(), ProblemCode> {
    use crate::NoChargeReason;
    use billium_rating::PriceTerms;

    if run.result.totals.gross.minor > 0 && approval.is_none() {
        return Ok(());
    }
    let approved = run.result.totals.gross.minor == 0
        && run.result.lines.iter().all(|line| {
            line.priced_amount
                .bytes()
                .all(|digit| matches!(digit, b'0' | b'.'))
        })
        && approval.is_some_and(|approval| {
            valid_reference(&approval.approval_ref)
                && billium_ledger::valid_digest(&approval.approval_digest)
                && run
                    .basis
                    .components
                    .iter()
                    .all(|component| match approval.reason {
                        NoChargeReason::ApprovedZeroPrice => match &component.price.terms {
                            PriceTerms::Fixed { amount } => amount.is_zero(),
                            PriceTerms::PerUnit { unit_price } => unit_price.is_zero(),
                            PriceTerms::TieredGraduated { tiers }
                            | PriceTerms::TieredVolume { tiers } => tiers
                                .iter()
                                .all(|tier| tier.unit_price.is_zero() && tier.flat_fee.is_zero()),
                        },
                        NoChargeReason::ApprovedZeroQuantity => {
                            component
                                .usage
                                .as_ref()
                                .is_some_and(|usage| usage.quantity.is_zero())
                                && !matches!(component.price.terms, PriceTerms::Fixed { .. })
                        }
                    })
        });
    if approved {
        Ok(())
    } else {
        Err(ProblemCode::ValidationInvalid)
    }
}

#[cfg(test)]
mod tests {
    use billium_core::DecimalId;
    use billium_rating::PriceKey;

    use super::*;
    use crate::{Calendar, Component, FoldPolicy, Frequency, GapPolicy};

    #[test]
    fn month_end_matches_pinned_php_calendar_cases() -> Result<(), Box<dyn std::error::Error>> {
        let terms = ScheduleTerms {
            component: Component {
                component_ref: "component-a".into(),
                customer_ref: "customer-a".into(),
                agreement_ref: "agreement-a".into(),
                billing_account_ref: "account-a".into(),
                price: PriceKey {
                    price_ref: "annual".into(),
                    version: DecimalId::new(1)?,
                },
            },
            purpose: Purpose::RecurringCharge,
            calendar: Calendar {
                anchor_local: "2024-01-31T00:00:00".parse()?,
                timezone: "Etc/UTC".into(),
                frequency: Frequency::Month,
                interval_count: 1,
                end_of_month: false,
                dst_fold_policy: FoldPolicy::EarlierOffset,
                dst_gap_policy: GapPolicy::ShiftForward,
                cutoff_seconds: 3600,
            },
        };
        let january = quote(&terms, 0)?;
        let february = quote(&terms, 1)?;
        assert_eq!(january.service_period.end, february.service_period.start);
        assert_eq!(january.cutoff_at.to_string(), "2024-01-30T23:00:00Z");
        assert_eq!(
            february.service_period.start.to_string(),
            "2024-02-29T00:00:00Z"
        );
        assert_eq!(
            february.service_period.end.to_string(),
            "2024-03-31T00:00:00Z"
        );
        Ok(())
    }

    #[test]
    fn identity_hash_preserves_the_pinned_php_micros() -> Result<(), ProblemCode> {
        fn reference(start: &str) -> Result<String, ProblemCode> {
            let period = RatingPeriod {
                start: start.parse().map_err(|_| ProblemCode::ValidationInvalid)?,
                end: "2024-02-01T00:00:00Z"
                    .parse()
                    .map_err(|_| ProblemCode::ValidationInvalid)?,
            };
            occurrence_ref(
                "seller-a",
                "test",
                "component-a",
                Purpose::RecurringCharge,
                period,
            )
        }
        let original = reference("2024-01-01T00:00:00Z")?;
        assert_eq!(
            original,
            "occ_bee65e191b123cc92b0e6ac0c65befb0157d8b0556e5e520"
        );
        assert_eq!(original, reference("2024-01-01T00:00:00.000000Z")?);
        assert_ne!(original, reference("2024-01-01T00:00:00.000001Z")?);
        Ok(())
    }
}
