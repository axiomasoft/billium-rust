use super::super::{query::problem, receipt::unavailable};
use crate::{PgStore, TenantScope, TenantTx};
use billium_core::{DecimalId, ProblemCode};
use billium_finbridge::{AckFacts, FactPage, FactWatermark, ReadFacts};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};

async fn watermark(tx: &mut TenantTx) -> Result<i64, ProblemCode> {
    sqlx::query_scalar("SELECT coalesce(max(cursor_seq),0) FROM billium_accounting_fact")
        .fetch_one(tx.conn())
        .await
        .map_err(unavailable)
}

impl SemanticQuery<FactWatermark> for PgStore {
    type Context = TenantScope;
    type Output = i64;
    fn execute<'a>(&'a self, ctx: &'a TenantScope, _: FactWatermark) -> PortFuture<'a, i64> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let head = watermark(&mut tx).await?;
            tx.commit().await.map_err(problem)?;
            Ok(head)
        })
    }
}

impl SemanticQuery<ReadFacts> for PgStore {
    type Context = TenantScope;
    type Output = FactPage;
    fn execute<'a>(&'a self, ctx: &'a TenantScope, query: ReadFacts) -> PortFuture<'a, FactPage> {
        Box::pin(async move {
            let query = query.validate()?;
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(
                "SELECT cursor_seq,envelope FROM billium_accounting_fact WHERE cursor_seq > $1 ORDER BY cursor_seq LIMIT $2"
            ).bind(query.after_cursor).bind(i64::from(query.limit)).fetch_all(tx.conn()).await.map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(FactPage {
                through: rows.last().map_or(query.after_cursor, |row| row.0),
                envelopes: rows.into_iter().map(|(_, envelope)| envelope).collect(),
            })
        })
    }
}

impl CommandBus<AckFacts> for PgStore {
    type Context = TenantScope;
    type Receipt = DecimalId;
    fn dispatch<'a>(
        &'a self,
        ctx: &'a TenantScope,
        key: &'a str,
        ack: AckFacts,
    ) -> PortFuture<'a, DecimalId> {
        Box::pin(async move {
            // The position itself is the replay key within a subscriber's scope.
            if key != ack.through.to_string()
                || ack.subscriber.is_empty()
                || ack.subscriber.len() > 200
            {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let mut tx = self.begin_write(ctx).await.map_err(problem)?;
            if ack.through.get() > watermark(&mut tx).await? {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let through: i64 = sqlx::query_scalar(
                "INSERT INTO billium_accounting_ack AS a (subscriber, through_seq) VALUES ($1,$2)
                 ON CONFLICT (tenant_id,installation_ref,seller_ref,environment,subscriber)
                 DO UPDATE SET through_seq=greatest(a.through_seq,excluded.through_seq) RETURNING through_seq"
            ).bind(ack.subscriber).bind(ack.through.get()).fetch_one(tx.conn()).await.map_err(unavailable)?;
            tx.commit().await.map_err(problem)?;
            Ok(DecimalId::new(through).map_err(|_| ProblemCode::LookupUnavailable)?)
        })
    }
}
