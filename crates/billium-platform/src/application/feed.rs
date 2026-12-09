use billium_core::ProblemCode;
use std::collections::BTreeSet;

use crate::{FeedContract, FeedFilter};

/// Resolve the distinct snapshot sources pinned by the selection, and whether
/// any selected contract needs the replay tail from origin.
pub fn plan_feed_sources(
    filter: &FeedFilter,
    catalog: &[FeedContract],
) -> Result<(Vec<String>, bool), ProblemCode> {
    let mut sources = BTreeSet::new();
    let mut replay_only = false;
    for event_type in &filter.event_types {
        let mut entries = catalog
            .iter()
            .filter(|entry| entry.event_type == event_type);
        let entry = entries.next().ok_or(ProblemCode::SchemaUnsupported)?;
        if entries.next().is_some() {
            return Err(ProblemCode::SchemaUnsupported);
        }
        match entry.snapshot_source {
            Some(source) => {
                sources.insert(source.to_owned());
            }
            None => replay_only = true,
        }
    }
    Ok((sources.into_iter().collect(), replay_only))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EVENT_CONTRACT_REVISION, EVENT_ENVELOPE_SCHEMA};

    #[test]
    fn pins_only_selected_sources_and_preserves_the_replay_requirement() -> Result<(), ProblemCode>
    {
        let catalog = [
            FeedContract {
                event_type: "obligation.created.v1",
                snapshot_source: Some("ledger.obligations"),
            },
            FeedContract {
                event_type: "obligation.updated.v1",
                snapshot_source: Some("ledger.obligations"),
            },
            FeedContract {
                event_type: "invoice.issued.v1",
                snapshot_source: Some("ledger.invoices"),
            },
            FeedContract {
                event_type: "account.changed.v1",
                snapshot_source: None,
            },
        ];
        let mut filter = FeedFilter {
            event_contract_revision: EVENT_CONTRACT_REVISION.into(),
            envelope_schemas: vec![EVENT_ENVELOPE_SCHEMA.into()],
            event_types: vec![
                "obligation.updated.v1".into(),
                "obligation.created.v1".into(),
                "obligation.updated.v1".into(),
            ],
        };
        filter.normalize()?;
        assert_eq!(
            filter.event_types,
            ["obligation.created.v1", "obligation.updated.v1"]
        );
        assert_eq!(
            plan_feed_sources(&filter, &catalog)?,
            (vec!["ledger.obligations".into()], false)
        );
        filter.event_types.push("account.changed.v1".into());
        assert_eq!(
            plan_feed_sources(&filter, &catalog)?,
            (vec!["ledger.obligations".into()], true)
        );
        assert_eq!(
            plan_feed_sources(&filter, &catalog[..3]),
            Err(ProblemCode::SchemaUnsupported)
        );
        Ok(())
    }
}
