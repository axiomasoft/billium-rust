use crate::SemanticQuery;
use crate::{CommandLeaseEpoch, PgStore, StoreError, TenantScope};
use billium_core::{ProblemCode, ProblemDetails};
use billium_ports::PortFuture;
use sea_query::{Expr, ExprTrait, PostgresQueryBuilder, Query};
use sea_query_sqlx::SqlxBinder;
use sqlx::AssertSqlSafe;

impl SemanticQuery<CommandLeaseEpoch> for PgStore {
    type Context = TenantScope;
    type Output = Option<i64>;

    fn execute<'a>(
        &'a self,
        ctx: &'a TenantScope,
        query: CommandLeaseEpoch,
    ) -> PortFuture<'a, Self::Output> {
        Box::pin(async move {
            let mut tx = self.begin_read(ctx).await.map_err(problem)?;
            let (sql, args) = Query::select()
                .column("lease_epoch")
                .from((self.schema.0.clone(), "billium_feed_command_lease"))
                .and_where(Expr::col("lease_key").eq(query.0))
                .build_sqlx(PostgresQueryBuilder);
            // SeaQuery quotes the table identifier and binds the caller's lease key.
            let epoch = sqlx::query_scalar_with(AssertSqlSafe(sql), args)
                .fetch_optional(tx.conn())
                .await
                .map_err(StoreError::from)
                .map_err(problem)?;
            tx.commit().await.map_err(problem)?;
            Ok(epoch)
        })
    }
}

pub(super) fn problem(error: StoreError) -> ProblemDetails {
    match error {
        StoreError::RuntimeRole => ProblemCode::AuthDenied,
        _ => ProblemCode::LookupUnavailable,
    }
    .into()
}
