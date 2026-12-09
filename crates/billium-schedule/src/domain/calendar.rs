use billium_core::{ProblemCode, UtcTimestamp};
use billium_rating::RatingPeriod;
use jiff::{
    SignedDuration, Timestamp,
    civil::{Date, DateTime},
    tz::{AmbiguousOffset, TimeZone},
};
use serde::{Deserialize, Serialize};

/// Calendar cadence measured from the original anchor.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frequency {
    /// Calendar months.
    Month,
    /// Calendar years.
    Year,
}

/// Which instant to use when a local time occurs twice.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoldPolicy {
    /// Earlier instant of the repeated local time.
    EarlierOffset,
    /// Later instant of the repeated local time.
    LaterOffset,
}

/// How to resolve a local time skipped by a clock change.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapPolicy {
    /// Refuse a missing local boundary.
    Reject,
    /// Shift the requested time forward by the gap.
    ShiftForward,
}

/// Explicit calendar policy and the original local anchor.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Calendar {
    /// Local time with second precision.
    pub anchor_local: DateTime,
    /// IANA time zone.
    pub timezone: String,
    /// Month or year cadence.
    pub frequency: Frequency,
    /// Positive number of cadence units per period.
    pub interval_count: u16,
    /// Use the last day of the month rather than clamping the original day.
    pub end_of_month: bool,
    /// Explicit ambiguous-time handling.
    pub dst_fold_policy: FoldPolicy,
    /// Explicit skipped-time handling.
    pub dst_gap_policy: GapPolicy,
    /// Cutoff offset before the inclusive start.
    pub cutoff_seconds: u32,
}

/// How a local boundary was mapped onto UTC.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryKind {
    /// One matching instant.
    Exact,
    /// Fold resolved to the earlier instant.
    EarlierOffset,
    /// Fold resolved to the later instant.
    LaterOffset,
    /// Skipped local time moved forward by the offset change.
    ShiftForward,
}

/// Frozen local and UTC boundary evidence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Boundary {
    /// Inclusive start or exclusive end instant.
    pub utc: UtcTimestamp,
    /// Local time before resolving a gap or fold.
    pub requested_local: DateTime,
    /// Actual local time at the chosen instant.
    pub resolved_local: DateTime,
    /// UTC offset at the chosen instant in whole seconds.
    pub offset_seconds: i32,
    /// Rule used to resolve this boundary.
    pub disposition: BoundaryKind,
}

impl Calendar {
    pub(crate) fn resolve(
        &self,
        ordinal: u32,
    ) -> Result<(RatingPeriod, Boundary, Boundary, UtcTimestamp), ProblemCode> {
        if ordinal > 100_000
            || self.interval_count == 0
            || self.anchor_local.subsec_nanosecond() != 0
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        let zone = TimeZone::get(&self.timezone).map_err(invalid)?;
        let start = self.boundary(&zone, ordinal)?;
        let end = self.boundary(&zone, ordinal + 1)?;
        if start.utc.inner() >= end.utc.inner() {
            return Err(ProblemCode::ValidationInvalid);
        }
        let cutoff = start
            .utc
            .inner()
            .checked_sub(SignedDuration::from_secs(i64::from(self.cutoff_seconds)))
            .map_err(invalid)?;
        Ok((
            RatingPeriod {
                start: start.utc,
                end: end.utc,
            },
            start,
            end,
            utc(cutoff)?,
        ))
    }

    fn boundary(&self, zone: &TimeZone, ordinal: u32) -> Result<Boundary, ProblemCode> {
        let anchor = self.anchor_local;
        let cadence = match self.frequency {
            Frequency::Month => 1,
            Frequency::Year => 12,
        };
        let month_index = i64::from(anchor.year()) * 12 + i64::from(anchor.month()) - 1
            + i64::from(ordinal) * i64::from(self.interval_count) * cadence;
        let year = i16::try_from(month_index.div_euclid(12)).map_err(invalid)?;
        if !(1..=9999).contains(&year) {
            return Err(ProblemCode::ValidationInvalid);
        }
        let month = i8::try_from(month_index.rem_euclid(12) + 1).map_err(invalid)?;
        let last = Date::new(year, month, 1).map_err(invalid)?.last_of_month();
        let day = if self.end_of_month {
            last.day()
        } else {
            anchor.day().min(last.day())
        };
        let local = Date::new(year, month, day)
            .map_err(invalid)?
            .to_datetime(anchor.time());
        let ambiguous = zone.to_ambiguous_timestamp(local);
        let (instant, disposition) = match ambiguous.offset() {
            AmbiguousOffset::Unambiguous { .. } => (ambiguous.unambiguous(), BoundaryKind::Exact),
            AmbiguousOffset::Fold { .. } => match self.dst_fold_policy {
                FoldPolicy::EarlierOffset => (ambiguous.earlier(), BoundaryKind::EarlierOffset),
                FoldPolicy::LaterOffset => (ambiguous.later(), BoundaryKind::LaterOffset),
            },
            AmbiguousOffset::Gap { .. } if self.dst_gap_policy == GapPolicy::ShiftForward => {
                (ambiguous.later(), BoundaryKind::ShiftForward)
            }
            AmbiguousOffset::Gap { .. } => return Err(ProblemCode::ValidationInvalid),
        };
        let instant = instant.map_err(invalid)?;
        let resolved = instant.to_zoned(zone.clone());
        Ok(Boundary {
            utc: utc(instant)?,
            requested_local: local,
            resolved_local: resolved.datetime(),
            offset_seconds: resolved.offset().seconds(),
            disposition,
        })
    }
}

fn utc(timestamp: Timestamp) -> Result<UtcTimestamp, ProblemCode> {
    timestamp.to_string().parse().map_err(invalid)
}

fn invalid(_: impl std::fmt::Display) -> ProblemCode {
    ProblemCode::ValidationInvalid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_york_gap_and_fold_preserve_the_selected_boundary()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut calendar = Calendar {
            anchor_local: "2024-02-10T02:30:00".parse()?,
            timezone: "America/New_York".into(),
            frequency: Frequency::Month,
            interval_count: 1,
            end_of_month: false,
            dst_fold_policy: FoldPolicy::EarlierOffset,
            dst_gap_policy: GapPolicy::Reject,
            cutoff_seconds: 3600,
        };
        assert_eq!(calendar.resolve(0), Err(ProblemCode::ValidationInvalid));
        calendar.dst_gap_policy = GapPolicy::ShiftForward;
        let (_, _, gap, _) = calendar.resolve(0)?;
        assert_eq!(gap, calendar.resolve(1)?.1);
        assert_eq!(gap.disposition, BoundaryKind::ShiftForward);
        assert_eq!(gap.resolved_local.to_string(), "2024-03-10T03:30:00");
        assert_eq!(gap.utc.to_string(), "2024-03-10T07:30:00Z");
        calendar.anchor_local = "2024-10-03T01:30:00".parse()?;
        for (policy, disposition, expected, offset) in [
            (
                FoldPolicy::EarlierOffset,
                BoundaryKind::EarlierOffset,
                "2024-11-03T05:30:00Z",
                -14400,
            ),
            (
                FoldPolicy::LaterOffset,
                BoundaryKind::LaterOffset,
                "2024-11-03T06:30:00Z",
                -18000,
            ),
        ] {
            calendar.dst_fold_policy = policy;
            let (_, _, end, _) = calendar.resolve(0)?;
            assert_eq!(end, calendar.resolve(1)?.1);
            assert_eq!((end.disposition, end.offset_seconds), (disposition, offset));
            assert_eq!(end.utc.to_string(), expected);
        }
        Ok(())
    }
}
