use super::*;

pub(super) async fn assert_booking_entries(
    store: &billium_store_pg::PgStore,
    scope: &TenantScope,
    read: &SponsoredSlotBooking,
    receipt: &PrefixedUlid,
    duplicate: &PrefixedUlid,
) -> Result<(), Box<dyn Error>> {
    let mut tx = store.begin_read(scope).await?;
    let obligations: Vec<(String, String, String, i64, String, String)> = sqlx::query_as(
        "SELECT billing_account_ref,customer_ref,currency,amount_due_minor,basis_ref,obligation_ref
         FROM billium_obligation ORDER BY amount_due_minor DESC",
    )
    .fetch_all(tx.conn())
    .await?;
    assert_eq!(obligations.len(), 2);
    for (
        ((account, customer, currency, amount, basis, reference), occurrence),
        (expected_account, expected_customer, expected_amount),
    ) in obligations
        .into_iter()
        .zip([&read.base, &read.overage])
        .zip([
            ("partner-account", "partner", 12_000),
            ("original-account", "original-customer", 60),
        ])
    {
        assert_eq!(
            (
                account.as_str(),
                customer.as_str(),
                currency.as_str(),
                amount
            ),
            (expected_account, expected_customer, "RUB", expected_amount)
        );
        assert_eq!(basis, format!("rating:{}", occurrence.rated_basis_ref));
        let OccurrenceOutcome::Obligated { obligation_ref } = &occurrence.outcome else {
            return Err("missing obligation link".into());
        };
        assert_eq!(reference, obligation_ref.as_str());
    }
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT type FROM billium_outbox_event WHERE receipt_id=$1 ORDER BY type",
    )
    .bind(receipt.as_str())
    .fetch_all(tx.conn())
    .await?;
    assert_eq!(
        events,
        [
            "obligation.created.v1",
            "obligation.created.v1",
            "rating.basis.frozen.v1",
            "rating.basis.frozen.v1",
            "schedule.occurrence.ensured.v1",
            "schedule.occurrence.ensured.v1",
            "schedule.sponsored_slot.booked.v1",
        ]
    );
    let duplicate_events: i64 =
        sqlx::query_scalar("SELECT count(*) FROM billium_outbox_event WHERE receipt_id=$1")
            .bind(duplicate.as_str())
            .fetch_one(tx.conn())
            .await?;
    assert_eq!(duplicate_events, 0);
    tx.commit().await?;

    Ok(())
}
