use std::collections::BTreeSet;

use billium_core::{ProblemCode, UtcTimestamp};
use billium_ledger::{CloseSettlementIntent, DeclareSettlementIntent, NoEffectVerifier};
use billium_platform::{AppliedCommand, FinancialCommand, JsonObject, valid_reference};
use serde_json::json;

use super::{
    Mutation, ReceivableHandler, corrections::identity, related_id, unavailable, write_error,
};
use crate::TenantTx;

impl Mutation for DeclareSettlementIntent {
    const KIND: &'static str = "ledger.settlement_intent";
    fn business_ref(&self) -> Result<String, ProblemCode> {
        if self.policy_version != "pro_rata_open/1" {
            return Err(ProblemCode::PolicyUnknown);
        }
        if self.obligation_refs.is_empty()
            || self.obligation_refs.iter().any(|r| !valid_reference(r))
            || self.obligation_refs.iter().collect::<BTreeSet<_>>().len()
                != self.obligation_refs.len()
        {
            return Err(ProblemCode::ValidationInvalid);
        }
        identity(
            "intent",
            &self.business_intent_ref,
            &[&self.billing_account_ref],
        )
    }

    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        _: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let id = related_id(cmd, "sti")?;
        sqlx::query("INSERT INTO billium_settlement_intent (id,billing_account_ref,business_intent_ref,currency) VALUES ($1,$2,$3,$4)")
            .bind(id.as_str()).bind(&self.billing_account_ref).bind(&self.business_intent_ref).bind(self.currency.as_str())
            .execute(tx.conn()).await.map_err(write_error)?;
        let rows = sqlx::query("INSERT INTO billium_settlement_target (intent_id,billing_account_ref,currency,obligation_id,position)
            SELECT $1,$2,$3,o.id,t.pos-1 FROM unnest($4::text[]) WITH ORDINALITY t(ref,pos)
            JOIN billium_obligation o ON o.obligation_ref=t.ref WHERE o.billing_account_ref=$2 AND o.currency=$3")
            .bind(id.as_str()).bind(&self.billing_account_ref).bind(self.currency.as_str()).bind(&self.obligation_refs)
            .execute(tx.conn()).await.map_err(write_error)?;
        if usize::try_from(rows.rows_affected()).ok() != Some(self.obligation_refs.len()) {
            return Err(ProblemCode::ReferenceUnknown);
        }
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(&json!({
                "receipt_ref":reference,"business_intent_ref":self.business_intent_ref,"revision":1
            }))?,
            events: vec![],
        })
    }
}

impl ReceivableHandler<CloseSettlementIntent> {
    /// Install the collection owner that verifies no effect under its step lock in the dispatch transaction.
    pub fn with_no_effect_verifier(
        at: UtcTimestamp,
        verifier: impl NoEffectVerifier<TenantTx> + 'static,
    ) -> Self {
        let mut handler = Self::new(at);
        handler.closure_verifier = Some(Box::new(verifier));
        handler
    }
}

impl Mutation for CloseSettlementIntent {
    const KIND: &'static str = "ledger.settlement_intent_closure";
    const NEEDS_NO_EFFECT_PROOF: bool = true;

    fn business_ref(&self) -> Result<String, ProblemCode> {
        if self.expected_revision < 1 {
            return Err(ProblemCode::ValidationInvalid);
        }
        identity(
            "intent-closure",
            &self.closure_ref,
            &[
                &self.business_intent_ref,
                &self.billing_account_ref,
                &self.evidence_ref,
                &self.step_authorization_ref,
                &self.cause,
            ],
        )
    }
    async fn write(
        &self,
        tx: &mut TenantTx,
        cmd: &FinancialCommand,
        reference: &str,
        _: UtcTimestamp,
    ) -> Result<AppliedCommand, ProblemCode> {
        let (id, revision, status): (String, i32, String) = sqlx::query_as(
            "SELECT id,revision,status FROM billium_settlement_intent
            WHERE billing_account_ref=$1 AND business_intent_ref=$2 AND currency=$3 FOR UPDATE",
        )
        .bind(&self.billing_account_ref)
        .bind(&self.business_intent_ref)
        .bind(self.currency.as_str())
        .fetch_optional(tx.conn())
        .await
        .map_err(unavailable)?
        .ok_or(ProblemCode::ReferenceUnknown)?;
        let observed: bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM billium_observed_payment WHERE business_intent_ref=$1 AND parent_id IS NULL)")
            .bind(&self.business_intent_ref).fetch_one(tx.conn()).await.map_err(unavailable)?;
        if revision != self.expected_revision || status != "open" || observed {
            return Err(ProblemCode::IdempotencyConflict);
        }
        sqlx::query("INSERT INTO billium_settlement_intent_closure (intent_id,billing_account_ref,currency,receipt_id,evidence)
            VALUES ($1,$2,$3,$4,$5)").bind(&id).bind(&self.billing_account_ref).bind(self.currency.as_str())
            .bind(cmd.id().as_str()).bind(cmd.input().canonical()?).execute(tx.conn()).await.map_err(write_error)?;
        let revision: i32=sqlx::query_scalar("UPDATE billium_settlement_intent SET status='closed_no_effect',revision=revision+1 WHERE id=$1 RETURNING revision")
            .bind(id).fetch_one(tx.conn()).await.map_err(write_error)?;
        Ok(AppliedCommand {
            class: Self::KIND.into(),
            body: JsonObject::encode(&json!({"receipt_ref":reference,"revision":revision,
            "closure_ref": self.closure_ref,"business_intent_ref": self.business_intent_ref}))?,
            events: vec![],
        })
    }
}
