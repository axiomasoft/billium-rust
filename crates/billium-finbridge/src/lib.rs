//! Produce immutable FinBridge accounting facts from AR projection fields.
#![forbid(unsafe_code)]

mod adapters;
mod application;
mod domain;
mod ports;

pub use adapters::FactProjector;
pub use application::ProjectedFact;
pub use domain::balance::{BalanceAmounts, BalanceSnapshot, ReadBalance};
pub use domain::export::{AckFacts, BackfillAccountingEvent, FactPage, FactWatermark, ReadFacts};
pub use domain::{FactError, FactType};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn fact_rules_reject_invalid_links_channels_periods_and_settled_amounts() {
        let fixtures: Vec<Value> = serde_json::from_slice(include_bytes!(
            "../../../contracts/finbridge/fact_v1_examples.json"
        ))
        .unwrap();
        let mut invoice = fixtures
            .into_iter()
            .find(|v| v["factType"] == "invoice.issued")
            .unwrap();
        for key in ["schema", "sourceFactRef", "digest"] {
            invoice.as_object_mut().unwrap().remove(key);
        }
        let projector = FactProjector::new().unwrap();
        for (path, value) in [
            ("/factType", json!("refund.succeeded")),
            ("/factType", json!("credit_note.issued")),
            ("/settlementChannel", json!("bank_wire")),
            ("/servicePeriod", Value::Null),
            ("/servicePeriod/endDate", json!("2025-01-01")),
            ("/settledAdvanceRefs/0/settledGrossMinor", json!("0")),
            ("/settledAdvanceRefs/0/docDate", json!("2027-02-29")),
        ] {
            let mut invalid = invoice.clone();
            *invalid.pointer_mut(path).unwrap() = value;
            assert!(
                projector
                    .project(&serde_json::to_vec(&invalid).unwrap())
                    .is_err(),
                "{path}"
            );
        }
        let project = |value: &Value| {
            projector
                .project(&serde_json::to_vec(value).unwrap())
                .unwrap()
        };
        let first = project(&invoice);
        for field in ["settledAdvanceRefs", "advancePaymentRefs"] {
            invoice[field].as_array_mut().unwrap().reverse();
        }
        invoice["taxContext"]["vatRateCode"] = json!("VAT_10");
        let reordered = project(&invoice);
        assert_ne!(first.digest(), reordered.digest());
        assert_eq!(
            first.economic_content_sha256(),
            reordered.economic_content_sha256()
        );
    }
}
