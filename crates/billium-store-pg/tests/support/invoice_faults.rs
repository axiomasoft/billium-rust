use billium_ledger::{IssueInvoice, prepare_command};
use billium_ports::CommandBus;
use billium_store_pg::{FinancialContext, PgFinancialRunner, PgStore, ReceivableHandler};
use billium_testkit::TestPg19;
use sqlx::{Connection, PgConnection};
use std::error::Error;

use super::ledger_fixture::id;

pub(super) async fn check(
    pg: &TestPg19,
    store: &PgStore,
    ctx: &FinancialContext,
    issue: &PgFinancialRunner<ReceivableHandler<IssueInvoice>>,
    input: &IssueInvoice,
) -> Result<(), Box<dyn Error>> {
    let mut admin = PgConnection::connect(&pg.admin_url()).await?;
    // nextval survives rollback, so each failure has an independent witness.
    sqlx::raw_sql("CREATE SEQUENCE billing_test.fault_hits;
        GRANT USAGE ON SEQUENCE billing_test.fault_hits TO billium_app;
        CREATE FUNCTION billing_test.interrupt_issue() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN PERFORM nextval('billing_test.fault_hits'); RAISE EXCEPTION 'injected issue failure'; END $$")
        .execute(&mut admin).await?;
    macro_rules! fault {
        ($table:literal, $operation:literal) => {
            (
                $table,
                concat!(
                    "CREATE TRIGGER interrupt_issue AFTER ",
                    $operation,
                    " ON billing_test.",
                    $table,
                    " FOR EACH ROW EXECUTE FUNCTION billing_test.interrupt_issue()"
                ),
                concat!("DROP TRIGGER interrupt_issue ON billing_test.", $table),
            )
        };
    }
    for (index, (table, install, remove)) in [
        fault!("billium_invoice", "UPDATE"),
        fault!("billium_idempotency_receipt", "UPDATE"),
        fault!("billium_outbox_event", "INSERT"),
        fault!("billium_accounting_fact", "INSERT"),
    ]
    .into_iter()
    .enumerate()
    {
        sqlx::query(install).execute(&mut admin).await?;
        let failed = issue
            .dispatch(ctx, "issue-invoice-a", prepare_command(id(5)?, input)?)
            .await;
        assert!(failed.is_err(), "{table}");
        let hits: i64 =
            sqlx::query_scalar("SELECT last_value FROM billing_test.fault_hits WHERE is_called")
                .fetch_one(&mut admin)
                .await?;
        assert_eq!(hits, i64::try_from(index + 1)?);
        sqlx::query(remove).execute(&mut admin).await?;
        let mut tx = store.begin_read(&ctx.scope).await?;
        let state: (String, i32, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT status, revision,
             (SELECT count(*) FROM billium_idempotency_receipt WHERE id=$1),
             (SELECT count(*) FROM billium_outbox_event WHERE receipt_id=$1),
             (SELECT count(*) FROM billium_accounting_fact),
             (SELECT count(*) FROM billium_balance_checkpoint)
             FROM billium_invoice WHERE invoice_ref='invoice-a'",
        )
        .bind(id(5)?.as_str())
        .fetch_one(tx.conn())
        .await?;
        assert_eq!(state, ("draft".into(), 1, 0, 0, 0, 0), "{table}");
        tx.commit().await?;
    }
    Ok(())
}
