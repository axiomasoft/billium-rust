use super::{canonical, checksum};
use crate::HistoryKey;
use billium_core::{CurrencyCode, DecimalId, ProblemCode, decimal_i64};
use billium_platform::{FeedCursor, JsonObject};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Amount {
    currency: CurrencyCode,
    #[serde(with = "decimal_i64")]
    amount_minor: i64,
}

#[derive(Deserialize)]
struct Series {
    series_ref: String,
    period_key: String,
    next_number: DecimalId,
}

type Row<'a> = (&'a HistoryKey, &'a JsonObject);

/// Reconcile the latest revision of each logical source row at one signed barrier.
/// Table totals remain separate even for records in the same currency.
pub fn barrier_report<'a>(
    seller: &str,
    watermark: &FeedCursor,
    rows: impl IntoIterator<Item = Row<'a>>,
) -> Result<JsonObject, ProblemCode> {
    let mut latest = BTreeMap::<_, Row<'a>>::new();
    for (key, columns) in rows {
        let slot = latest
            .entry((&key.table, &key.source_id))
            .or_insert((key, columns));
        if slot.0.revision == key.revision && slot.1 != columns {
            return Err(ProblemCode::IdempotencyConflict);
        }
        if slot.0.revision < key.revision {
            *slot = (key, columns);
        }
    }
    let rows: Vec<_> = latest.into_values().collect();
    let mut counts = BTreeMap::<_, usize>::new();
    let mut groups = BTreeMap::<CurrencyCode, Vec<Row<'a>>>::new();
    let mut amounts = BTreeMap::<CurrencyCode, BTreeMap<&str, i128>>::new();
    let mut series = BTreeMap::new();
    let (mut retained, mut delivered) = (0usize, 0usize);
    for &(key, columns) in &rows {
        *counts.entry(&key.table).or_default() += 1;
        let fields: serde_json::Value = columns.decode()?;
        if let Some(currency) = fields.get("currency").filter(|v| !v.is_null()) {
            let code: CurrencyCode = serde_json::from_value(currency.clone())
                .map_err(|_| ProblemCode::ValidationInvalid)?;
            groups.entry(code).or_default().push((key, columns));
        }
        if fields.get("amount_minor").is_some_and(|v| !v.is_null()) {
            let a: Amount = columns.decode()?;
            *amounts
                .entry(a.currency)
                .or_default()
                .entry(&key.table)
                .or_default() += i128::from(a.amount_minor);
        }
        match key.table.as_str() {
            "billium_document_series" => {
                let s: Series = columns.decode()?;
                if series
                    .insert((s.series_ref, s.period_key), s.next_number)
                    .is_some()
                {
                    return Err(ProblemCode::IdempotencyConflict);
                }
            }
            "billium_outbox_delivery" | "billium_outbox_command_delivery" => {
                match fields["status"].as_str() {
                    Some("pending" | "parked" | "in_flight") => retained += 1,
                    Some("delivered") => delivered += 1,
                    _ => return Err(ProblemCode::ValidationInvalid),
                }
            }
            _ => {}
        }
    }
    let mut currencies = BTreeMap::new();
    for (code, group) in groups {
        let totals = amounts
            .remove(&code)
            .unwrap_or_default()
            .into_iter()
            .map(|(table, sum)| {
                Ok((
                    table,
                    i64::try_from(sum)
                        .map_err(|_| ProblemCode::ValidationInvalid)?
                        .to_string(),
                ))
            })
            .collect::<Result<BTreeMap<_, _>, ProblemCode>>()?;
        currencies.insert(code.as_str(),json!({"count":group.len(),"minorByTable":totals,"digest":checksum(&canonical(&group)?)}));
    }
    let numbers: Vec<_> = series.into_iter().map(|((series,period),next)|json!({"seriesRef":series,"periodKey":period,"nextNumber":next})).collect();
    JsonObject::encode(
        &json!({"sellerRef":seller,"watermark":watermark,"counts":counts,
        "digest":checksum(&canonical(&rows)?),"currencies":currencies,"numberSeries":numbers,
        "retainedUndelivered":retained,"suppressedDelivered":delivered}),
    )
}

#[cfg(test)]
mod tests {
    use crate::{HistoryExport, TailEntry, barrier_report};

    #[test]
    fn report_at_filtered_barrier_matches_the_frozen_source()
    -> Result<(), Box<dyn std::error::Error>> {
        let export: HistoryExport = serde_json::from_str(include_str!(
            "../../../../conformance/import/ledger-history.json"
        ))?;
        let golden: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../conformance/import/frozen-tail.json"
        ))?;
        let tail: Vec<TailEntry> = serde_json::from_value(golden["entries"].clone())?;
        let watermark = serde_json::from_value(golden["throughCursor"].clone())?;
        let rows = export
            .snapshot
            .iter()
            .chain(export.tail.iter().chain(&tail).map(|entry| &entry.row));
        let report = barrier_report(
            &export.scope.seller_ref,
            &watermark,
            rows.map(|row| (&row.key, &row.columns)),
        )?;
        assert_eq!(report.decode::<serde_json::Value>()?, golden["report"]);
        Ok(())
    }
}
