use crate::adapters::{history::require_recovery, query::problem, receipt::unavailable};
use crate::{PgStore, TenantScope};
use billium_core::{PrefixedUlid, ProblemCode};
use billium_finbridge::BackfillAccountingEvent;
use billium_platform::{JsonObject, OutboxEvent};
use billium_ports::{CommandBus, PortFuture};

impl CommandBus<BackfillAccountingEvent> for PgStore {
    type Context = TenantScope;
    type Receipt = ();

    fn dispatch<'a>(
        &'a self,
        scope: &'a TenantScope,
        key: &'a str,
        BackfillAccountingEvent(id): BackfillAccountingEvent,
    ) -> PortFuture<'a, ()> {
        Box::pin(async move {
            if id.prefix() != "evt" || id.as_str() != key {
                return Err(ProblemCode::ValidationInvalid.into());
            }
            let mut tx = self.begin_write(scope).await.map_err(problem)?;
            let export = tx.accounting.clone().ok_or(ProblemCode::AuthDenied)?;
            require_recovery(&mut tx).await?;
            let (receipt, topic, occurred, payload): (String,String,String,String) = sqlx::query_as(
                r#"SELECT receipt_id,type,to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),payload
                   FROM billium_outbox_event WHERE id=$1"#,
            ).bind(key).fetch_optional(tx.conn()).await.map_err(unavailable)?
             .ok_or(ProblemCode::ReferenceUnknown)?;
            let event = OutboxEvent {
                id,
                topic,
                occurred_at: occurred
                    .parse()
                    .map_err(|_| ProblemCode::RecoveryRequired)?,
                payload: JsonObject::parse(payload.as_bytes())?,
            };
            let receipt = PrefixedUlid::parse_with_prefix("cmd", &receipt)
                .map_err(|_| ProblemCode::RecoveryRequired)?;
            export.publish(&mut tx, &receipt, &event).await?;
            tx.commit().await.map_err(problem)?;
            Ok(())
        })
    }
}
