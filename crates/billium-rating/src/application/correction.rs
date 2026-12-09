use billium_core::{PrefixedUlid, ProblemCode};

use crate::{FrozenUsage, RatedMoney, RatingEngine, RatingRun};

/// Replace the source of a single metered line and calculate its delta against
/// the last effective booking using the frozen commercial and tax terms.
pub fn rerate_usage(
    previous: &RatingRun,
    run_ref: PrefixedUlid,
    usage: FrozenUsage,
) -> Result<(RatingRun, RatedMoney), ProblemCode> {
    let mut basis = previous.basis.clone();
    let [component] = basis.components.as_mut_slice() else {
        return Err(ProblemCode::ValidationInvalid);
    };
    let original = component
        .usage
        .as_ref()
        .ok_or(ProblemCode::ValidationInvalid)?;
    if usage.revision <= original.revision
        || usage.metric_ref != original.metric_ref
        || usage.metric_version != original.metric_version
        || usage.source.group != original.source.group
    {
        return Err(ProblemCode::UsageConflict);
    }
    basis.occurrence.source_digest = usage.source.snapshot_digest.clone();
    component.input.usage = Some(usage.source.clone());
    component.usage = Some(usage);
    let corrected = RatingEngine::run(run_ref, basis)?;
    let delta = difference(corrected.result.totals, previous.result.totals)?;
    Ok((corrected, delta))
}

fn difference(current: RatedMoney, prior: RatedMoney) -> Result<RatedMoney, ProblemCode> {
    let invalid = |_| ProblemCode::ValidationInvalid;
    let delta = RatedMoney {
        net: current.net.checked_sub(prior.net).map_err(invalid)?,
        tax: current.tax.checked_sub(prior.tax).map_err(invalid)?,
        gross: current.gross.checked_sub(prior.gross).map_err(invalid)?,
    };
    if current.gross.minor < 0
        || [delta.net.minor, delta.tax.minor]
            .into_iter()
            .any(|minor| minor != 0 && minor.signum() != delta.gross.minor.signum())
    {
        return Err(ProblemCode::ValidationInvalid);
    }
    Ok(delta)
}
