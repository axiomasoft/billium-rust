use billium_finbridge::FactProjector;
use billium_store_pg::{PgStore, TenantScope};
use serde_json::{Value, json};
use std::error::Error;

/// Install a fact as written by the producer before balance checkpoints existed.
pub(super) async fn seed(
    store: &PgStore,
    scope: &TenantScope,
    mut draft: Value,
) -> Result<Vec<u8>, Box<dyn Error>> {
    for field in ["schema", "sourceFactRef", "digest"] {
        draft
            .as_object_mut()
            .ok_or("missing draft object")?
            .remove(field);
    }
    draft["environment"] = json!("test");
    let fact = FactProjector::new()?.project(&serde_json::to_vec(&draft)?)?;
    let mut tx = store.begin_write(scope).await?;
    sqlx::query("INSERT INTO billium_idempotency_receipt (id,command_kind,command_key,digest) VALUES ('cmd_01J00000000000000000000000',$2,'seed',$1)")
        .bind(fact.digest()).bind(draft["factType"].as_str()).execute(tx.conn()).await?;
    sqlx::query("INSERT INTO billium_accounting_fact (id,receipt_id,event_id,cursor_seq,fact_type,aggregate_ref,source_fact_ref,digest,economic_sha256,envelope)
        VALUES ('fct_01J00000000000000000000000','cmd_01J00000000000000000000000','evt_01J00000000000000000000000',$6,$7,$1,$2,$3,$4,$5)")
        .bind(draft["aggregateRef"].as_str()).bind(fact.source_fact_ref()).bind(fact.digest()).bind(fact.economic_content_sha256()).bind(fact.canonical_bytes()).bind(draft["cursorSeq"].as_str().ok_or("missing cursor")?.parse::<i64>()?).bind(draft["factType"].as_str()).execute(tx.conn()).await?;
    tx.commit().await?;
    Ok(fact.canonical_bytes().to_vec())
}
