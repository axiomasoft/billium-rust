use super::super::{query::problem, receipt::unavailable};
use crate::{PgStore, TenantScope, TenantTx};
use billium_core::{CurrencyCode, Money, MoneyWire, ProblemCode};
use billium_finbridge::{BalanceAmounts, BalanceSnapshot, FactType, ReadBalance};
use billium_ports::{PortFuture, SemanticQuery};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoricalFact {
    fact_type: FactType,
    #[serde(deserialize_with = "MoneyWire::deserialize_finbridge")]
    money: MoneyWire,
}

async fn amounts_at(
    tx: &mut TenantTx,
    currency: CurrencyCode,
    through: i64,
) -> Result<BalanceAmounts, ProblemCode> {
    let (mut after, ar, cash, exposure): (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT cursor_seq,open_ar,unapplied_cash,open_exposure FROM billium_balance_checkpoint
         WHERE currency=$1 AND cursor_seq <= $2 ORDER BY cursor_seq DESC LIMIT 1",
    )
    .bind(currency.as_str())
    .bind(through)
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?
    .unwrap_or_default();
    let mut amounts = BalanceAmounts::new(ar, cash, exposure);
    // Older producer versions wrote only facts. Fold any uncheckpointed tail in
    // bounded pages, also during rolling upgrades with both versions writing.
    while after < through {
        let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(
            "SELECT f.cursor_seq,f.envelope FROM billium_accounting_fact f
             WHERE f.cursor_seq > $1 AND f.cursor_seq <= $2 AND NOT EXISTS
               (SELECT FROM billium_balance_checkpoint c WHERE c.cursor_seq=f.cursor_seq)
             ORDER BY f.cursor_seq LIMIT 128",
        )
        .bind(after)
        .bind(through)
        .fetch_all(tx.conn())
        .await
        .map_err(unavailable)?;
        if rows.is_empty() {
            break;
        }
        for (cursor, envelope) in rows {
            let fact: HistoricalFact =
                serde_json::from_slice(&envelope).map_err(|_| ProblemCode::RecoveryRequired)?;
            if fact.money.0.currency == currency {
                amounts = amounts.checked_add(BalanceAmounts::movement(
                    fact.fact_type,
                    fact.money.0.minor,
                )?)?;
            }
            after = cursor;
        }
    }
    Ok(amounts)
}

pub(super) async fn record(
    tx: &mut TenantTx,
    cursor: i64,
    kind: FactType,
    money: Money,
) -> Result<(), ProblemCode> {
    let movement = BalanceAmounts::movement(kind, money.minor)?;
    let total = amounts_at(tx, money.currency, cursor - 1)
        .await?
        .checked_add(movement)?;
    sqlx::query("INSERT INTO billium_balance_checkpoint
        (cursor_seq,currency,ar_delta,cash_delta,exposure_delta,open_ar,unapplied_cash,open_exposure)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(cursor).bind(money.currency.as_str())
        .bind(movement.open_receivables_minor).bind(movement.unapplied_cash_minor).bind(movement.open_exposures_minor)
        .bind(total.open_receivables_minor).bind(total.unapplied_cash_minor).bind(total.open_exposures_minor)
        .execute(tx.conn()).await.map_err(unavailable)?;
    Ok(())
}

impl SemanticQuery<ReadBalance> for PgStore {
    type Context = TenantScope;
    type Output = BalanceSnapshot;
    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        query: ReadBalance,
    ) -> PortFuture<'a, BalanceSnapshot> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            if query.at_cursor_seq != 0
                && !sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT FROM billium_accounting_fact WHERE cursor_seq=$1)",
                )
                .bind(query.at_cursor_seq)
                .fetch_one(tx.conn())
                .await
                .map_err(unavailable)?
            {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let amounts = amounts_at(&mut tx, query.currency, query.at_cursor_seq).await?;
            tx.commit().await.map_err(problem)?;
            Ok(query.snapshot(amounts)?)
        })
    }
}
