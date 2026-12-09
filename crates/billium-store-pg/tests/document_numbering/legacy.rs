//! Exercise the donor's deferred validation on populated source tables before using
//! its frozen series watermark in the Rust issuer.
use std::error::Error;

use billium_import::{HistoryExport, TailEntry, barrier_report};
use billium_testkit::TestPg19;
use serde::Deserialize;
use sqlx::{Connection, Executor, PgConnection};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tail {
    entries: Vec<TailEntry>,
    through_cursor: billium_platform::FeedCursor,
}

pub(super) async fn validated_next_number(pg: &TestPg19) -> Result<i64, Box<dyn Error>> {
    let source: HistoryExport = serde_json::from_str(include_str!(
        "../../../../conformance/import/ledger-history.json"
    ))?;
    let tail: Tail = serde_json::from_str(include_str!(
        "../../../../conformance/import/frozen-tail.json"
    ))?;
    let mut conn = PgConnection::connect(&pg.admin_url()).await?;
    conn.execute("CREATE TEMP TABLE billium_document_finalization (document_type text CHECK (document_type IN ('invoice','credit_note')));
                  CREATE TEMP TABLE billium_document_series (document_type text CHECK (document_type IN ('invoice','credit_note')));
                  CREATE TEMP TABLE billium_document_legal (id bigint PRIMARY KEY,document_type text CHECK (document_type IN ('invoice','credit_note')),
                    legal_number text, linked_invoice_ref text, linked_invoice_document_id bigint);
                  INSERT INTO billium_document_finalization VALUES ('invoice');
                  INSERT INTO billium_document_series VALUES ('invoice');").await?;
    let historical = source
        .snapshot
        .iter()
        .find(|r| r.key.table == "billium_document_legal")
        .ok_or("missing source invoice")?;
    let columns: serde_json::Value = historical.columns.decode()?;
    sqlx::query("INSERT INTO pg_temp.billium_document_legal(id,document_type,legal_number) VALUES ($1,'invoice',$2)")
        .bind(historical.key.source_id.parse::<i64>()?).bind(columns["legal_number"].as_str().ok_or("missing legal number")?).execute(&mut conn).await?;
    conn.execute("INSERT INTO pg_temp.billium_document_legal(id,document_type,legal_number,linked_invoice_ref)
                  VALUES (3002,'invoice','INV-2','src-inv-3001')").await?;
    conn.execute(include_str!("legacy_constraints.sql")).await?;
    // 600006 records the upgrade. The separate owner validation scan catches an
    // invalid historical row even though NOT VALID already checks new writes.
    const VALIDATE: &str = include_str!("validate_closing.sql");
    let failure = sqlx::raw_sql(VALIDATE)
        .execute(&mut conn)
        .await
        .err()
        .ok_or("unpaired historical invoice link passed validation")?;
    assert_eq!(
        failure.as_database_error().and_then(|e| e.constraint()),
        Some("billium_document_legal_invoice_link_check")
    );
    conn.execute("UPDATE pg_temp.billium_document_legal SET linked_invoice_ref=NULL WHERE id=3002")
        .await?;
    conn.execute(VALIDATE).await?;
    let validated: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_constraint WHERE connamespace=pg_my_temp_schema()
        AND conname IN ('billium_document_finalization_document_type_check','billium_document_series_document_type_check',
        'billium_document_legal_document_type_check','billium_document_legal_invoice_fk','billium_document_legal_closing_type_check',
        'billium_document_legal_invoice_link_check') AND convalidated").fetch_one(&mut conn).await?;
    assert_eq!(validated, 6);
    let number: String =
        sqlx::query_scalar("SELECT legal_number FROM pg_temp.billium_document_legal WHERE id=3001")
            .fetch_one(&mut conn)
            .await?;
    assert_eq!(number, "HIST-2026-003001");
    let rows = source
        .snapshot
        .iter()
        .chain(source.tail.iter().chain(&tail.entries).map(|e| &e.row));
    let report: serde_json::Value = barrier_report(
        &source.scope.seller_ref,
        &tail.through_cursor,
        rows.map(|r| (&r.key, &r.columns)),
    )?
    .decode()?;
    assert_eq!(
        report["numberSeries"],
        serde_json::json!([{"periodKey":"2026","seriesRef":"INV","nextNumber":"3010"}])
    );
    Ok(report["numberSeries"][0]["nextNumber"]
        .as_str()
        .ok_or("missing next number")?
        .parse()?)
}
