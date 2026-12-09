use billium_core::{PrefixedUlid, ProblemCode};
use billium_platform::{OutboxCommand, valid_reference};

use super::receipt::unavailable;
use crate::TenantTx;

impl TenantTx {
    /// Record a prepared internal command and freeze destinations inside the
    /// caller's admitted financial command, alongside its domain writes.
    pub async fn record_command(
        &mut self,
        receipt_id: &PrefixedUlid,
        command: &OutboxCommand,
        destinations: &[String],
    ) -> Result<(), ProblemCode> {
        let destinations = checked_destinations(destinations.to_vec())?;
        let envelope = command.canonical()?;
        let inserted = sqlx::query(
            "INSERT INTO billium_outbox_command (id, receipt_id, command_ref, owner_module_id, envelope)
             VALUES ($1,$2,$3,$4,$5) ON CONFLICT (tenant_id, installation_ref, seller_ref, environment, command_ref) DO NOTHING",
        )
        .bind(command.id.as_str())
        .bind(receipt_id.as_str())
        .bind(&command.command_ref)
        .bind(&command.owner_module)
        .bind(&envelope)
        .execute(self.conn())
        .await
        .map_err(unavailable)?
        .rows_affected();
        if inserted == 1 {
            return enqueue(self, &command.id, &destinations).await;
        }
        let same: bool = sqlx::query_scalar(
            "SELECT owner_module_id = $2 AND envelope = $3 AND $4::text[] =
                ARRAY(SELECT destination_ref FROM billium_outbox_delivery
                      WHERE message_id = c.id ORDER BY destination_ref)
             FROM billium_outbox_command c WHERE command_ref = $1",
        )
        .bind(&command.command_ref)
        .bind(&command.owner_module)
        .bind(&envelope)
        .bind(&destinations)
        .fetch_one(self.conn())
        .await
        .map_err(unavailable)?;
        if !same {
            return Err(ProblemCode::IdempotencyConflict);
        }
        Ok(())
    }
}

pub(super) fn checked_destinations(mut refs: Vec<String>) -> Result<Vec<String>, ProblemCode> {
    if !refs.iter().all(|value| valid_reference(value)) {
        return Err(ProblemCode::ValidationInvalid);
    }
    refs.sort_unstable();
    refs.dedup();
    Ok(refs)
}

pub(super) async fn enqueue(
    tx: &mut TenantTx,
    id: &PrefixedUlid,
    destinations: &[String],
) -> Result<(), ProblemCode> {
    if !destinations.is_empty() {
        sqlx::query(
            "INSERT INTO billium_outbox_delivery (message_id, destination_ref)
             SELECT $1, destination FROM unnest($2::text[]) AS destination",
        )
        .bind(id.as_str())
        .bind(destinations)
        .execute(tx.conn())
        .await
        .map_err(unavailable)?;
    }
    Ok(())
}
