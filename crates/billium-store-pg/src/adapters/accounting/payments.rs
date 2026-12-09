use super::{Source, field, unavailable};
use crate::{
    TenantTx,
    adapters::{control_receipt::with_prefix, receivables::invoice_money},
};
use billium_core::{MoneyWire, PrefixedUlid, ProblemCode, scan_json_strict};
use billium_platform::OutboxEvent;
use serde_json::{Value, json};
use sqlx::Row;

async fn buyer(tx: &mut TenantTx, intent: &str) -> Result<String, ProblemCode> {
    let customers:Vec<String> = sqlx::query_scalar("SELECT DISTINCT o.customer_ref FROM billium_settlement_intent i
        JOIN billium_settlement_target t ON t.intent_id=i.id JOIN billium_obligation o ON o.id=t.obligation_id
        WHERE i.business_intent_ref=$1 LIMIT 2").bind(intent).fetch_all(tx.conn()).await.map_err(unavailable)?;
    match customers.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(ProblemCode::RecoveryRequired),
    }
}

pub(super) async fn posted(
    tx: &mut TenantTx,
    receipt: &PrefixedUlid,
    event: &OutboxEvent,
) -> Result<Option<Source>, ProblemCode> {
    let body: Value = event.payload.decode()?;
    if event.topic == "payment.observation.v1" {
        // Only the callback reducer owns an authenticated, uniquely keyed actual amount.
        let row = sqlx::query("SELECT account_ref,stable_effect_id,actual_minor,currency FROM billium_execution_cash_effect WHERE id=$1")
            .bind(with_prefix(receipt,"fct")?.as_str()).fetch_optional(tx.conn()).await.map_err(unavailable)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let observed = field(&body, "observedAt")?
            .parse::<billium_core::UtcTimestamp>()
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        return Ok(Some(Source {
            kind: "payment.captured",
            aggregate: digest(&json!([
                row.try_get::<&str, _>("account_ref").map_err(unavailable)?,
                row.try_get::<&str, _>("stable_effect_id")
                    .map_err(unavailable)?
            ]))?,
            revision: 1,
            buyer: buyer(tx, field(&body, "businessIntentRef")?).await?,
            money: invoice_money(
                row.try_get("actual_minor").map_err(unavailable)?,
                row.try_get("currency").map_err(unavailable)?,
            )?,
            original: None,
            metadata: json!({"economicDate":&observed.to_string()[..10]}),
        }));
    }
    // A held observation alone has no quantified discrepancy basis.
    let Some(basis) = body["comparison_basis_digest"].as_str() else {
        return Ok(None);
    };
    let (intent,payment):(String,String) = sqlx::query_as("SELECT p.business_intent_ref,p.id FROM billium_refund_comparison c
        JOIN billium_observed_payment p ON p.id=c.payment_id WHERE c.receipt_id=$1 AND c.basis_digest=$2 AND c.mismatch")
        .bind(receipt.as_str()).bind(basis).fetch_one(tx.conn()).await.map_err(unavailable)?;
    let parse = |key| {
        field(&body, key)?
            .parse::<i128>()
            .map_err(|_| ProblemCode::ValidationInvalid)
    };
    let delta = parse("actual_minor")?.abs_diff(parse("expected_minor")?);
    let amount = i64::try_from(delta).map_err(|_| ProblemCode::ValidationInvalid)?;
    Ok(Some(Source {
        kind: "exposure.discrepancy",
        aggregate: digest(&json!([payment, basis]))?,
        revision: 1,
        buyer: buyer(tx, &intent).await?,
        money: invoice_money(amount, field(&body, "currency")?)?,
        original: None,
        metadata: Value::Null,
    }))
}

fn digest(identity: &Value) -> Result<String, ProblemCode> {
    scan_json_strict(identity.to_string().as_bytes())
        .and_then(|v| v.envelope_digest("digest"))
        .map_err(|_| ProblemCode::ValidationInvalid)
}

pub(super) fn actual(event: &OutboxEvent) -> Result<Option<Source>, ProblemCode> {
    let body: Value = event.payload.decode()?;
    let status = body["status"].as_str();
    if body["ambiguous"] == true
        || matches!(
            body["evidenceKind"].as_str(),
            Some("allocation" | "aggregate_only" | "bounded_projection")
        )
        || matches!(
            body["derivedFrom"].as_str(),
            Some("allocation" | "applied_projection" | "bounded_refunded_total")
        )
        || status.is_some_and(|s| !matches!(s, "succeeded" | "confirmed"))
    {
        return Ok(None);
    }
    let kind = match (event.topic.as_str(), body["operationKind"].as_str()) {
        ("payment.captured.v1", _) => "payment.captured",
        ("refund.succeeded.v1", _) => "refund.succeeded",
        ("payment.effect.outcome.v1", Some("capture")) if status.is_some() => "payment.captured",
        ("payment.effect.outcome.v1", Some("refund")) if status.is_some() => "refund.succeeded",
        _ => return Ok(None),
    };
    let account = body["providerAccountRef"]
        .as_str()
        .or(body["merchantAccountRef"].as_str());
    let effect = body["providerEffectRef"]
        .as_str()
        .or(body["stableEffectId"].as_str())
        .or_else(|| {
            (event.topic == "payment.effect.outcome.v1")
                .then(|| body["providerEvidenceRef"].as_str())
                .flatten()
        });
    let (Some(account), Some(effect)) = (account, effect) else {
        return Ok(None);
    };
    if account.is_empty() || effect.is_empty() {
        return Ok(None);
    }
    let wire = if let Some(value) = body.get("effectMoney").or(body.get("actualMoney")) {
        value.clone()
    } else if event.topic == "payment.effect.outcome.v1" {
        json!({"amount":body["effectTotal"],"currency":body["money"]["currency"]})
    } else {
        body["money"].clone()
    };
    let money: MoneyWire =
        serde_json::from_value(wire).map_err(|_| ProblemCode::ValidationInvalid)?;
    if money.0.minor <= 0 {
        return Ok(None);
    }
    Ok(Some(Source {
        kind,
        aggregate: digest(&json!([account, effect]))?,
        revision: 1,
        buyer: field(&body, "buyerPartyRef")?.to_owned(),
        money: money.0,
        original: body["originalFactRef"].as_str().map(str::to_owned),
        metadata: body,
    }))
}

pub(super) fn exposure(event: &OutboxEvent) -> Result<Option<Source>, ProblemCode> {
    let body: Value = event.payload.decode()?;
    let Some(entries) = body["contributingEffects"]
        .as_array()
        .filter(|v| !v.is_empty())
    else {
        return Ok(None);
    };
    let mut effects = Vec::new();
    for entry in entries {
        let effect = entry["providerEffectRef"]
            .as_str()
            .or(entry["effectRef"].as_str());
        let hash = entry["digest"]
            .as_str()
            .or(entry["evidenceDigest"].as_str());
        let revision = entry["revision"]
            .as_i64()
            .map(|n| n.to_string())
            .or_else(|| entry["revision"].as_str().map(str::to_owned));
        let (Some(effect), Some(hash), Some(revision)) = (effect, hash, revision) else {
            return Ok(None);
        };
        if effect.is_empty() || hash.is_empty() || revision.is_empty() {
            return Ok(None);
        }
        effects.push((effect, revision, hash));
    }
    effects.sort();
    let money = if let Some(wire) = body.get("exposureMoney").or(body.get("money")) {
        serde_json::from_value::<MoneyWire>(wire.clone())
            .map_err(|_| ProblemCode::ValidationInvalid)?
            .0
    } else {
        invoice_money(
            super::minor(&body, "exposure_minor")?,
            field(&body, "currency")?,
        )?
    };
    if money.minor <= 0 {
        return Ok(None);
    }
    let kind = match (event.topic.as_str(), body["reason"].as_str()) {
        ("exposure.over_refund.v1", _) => "exposure.over_refund",
        ("exposure.over_capture.v1", _) => "exposure.over_capture",
        (_, Some("over_refund")) => "exposure.over_refund",
        (_, Some("over_capture")) => "exposure.over_capture",
        _ => "exposure.discrepancy",
    };
    let basis = json!({"rootOperationRef":field(&body,"rootOperationRef")?,"reason":body["reason"].as_str().unwrap_or(kind),
        "money":money,"contributingEffects":effects});
    Ok(Some(Source {
        kind,
        aggregate: digest(&basis)?,
        revision: 1,
        buyer: field(&body, "buyerPartyRef")?.to_owned(),
        money,
        original: body["originalFactRef"].as_str().map(str::to_owned),
        metadata: body,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use billium_platform::JsonObject;

    fn event(topic: &str, body: &Value) -> OutboxEvent {
        OutboxEvent {
            id: PrefixedUlid::from_parts("evt", 0, 0, 1).unwrap(),
            topic: topic.to_owned(),
            occurred_at: "2026-12-01T00:00:00Z".parse().unwrap(),
            payload: JsonObject::encode(body).unwrap(),
        }
    }

    // Billium a3910f4, AccountingExceptionalEffectsTest::test_acc_rst_12_capture_100_two_refunds_70_plus_70_exports_140_cash_out_and_40_noncash_exposure.
    #[test]
    fn actual_refunds_and_noncash_exposure_retain_independent_identities() {
        let mut charge = json!({"status":"succeeded","providerAccountRef":"merchant-a","providerEffectRef":"capture",
            "effectMoney":{"amount":"1.00","currency":"RUB"},"buyerPartyRef":"buyer"});
        let capture = actual(&event("payment.captured.v1", &charge))
            .unwrap()
            .unwrap();
        assert_eq!(
            (capture.kind, capture.money.minor),
            ("payment.captured", 100)
        );
        charge["originalFactRef"] = json!(format!("sha256:{}", "a".repeat(64)));
        charge["effectMoney"]["amount"] = json!("0.70");
        let mut refunds = Vec::new();
        for effect in ["replacement", "late"] {
            charge["providerEffectRef"] = json!(effect);
            refunds.push(
                actual(&event("refund.succeeded.v1", &charge))
                    .unwrap()
                    .unwrap(),
            );
        }
        assert_ne!(refunds[0].aggregate, refunds[1].aggregate);
        assert!(
            refunds
                .iter()
                .all(|source| source.kind == "refund.succeeded" && source.original.is_some())
        );
        assert_eq!(
            refunds.iter().map(|source| source.money.minor).sum::<i64>(),
            140
        );
        charge["evidenceKind"] = json!("aggregate_only");
        assert!(
            actual(&event("refund.succeeded.v1", &charge))
                .unwrap()
                .is_none()
        );

        let mut discrepancy = json!({"reason":"over_refund","rootOperationRef":"root-a","buyerPartyRef":"buyer",
            "exposureMoney":{"amount":"0.40","currency":"RUB"},"contributingEffects":[
                {"effectRef":"replacement","revision":1,"digest":"first"},
                {"effectRef":"late","revision":"18","digest":"second"}]});
        let mapped = |body: &Value| {
            exposure(&event("exposure.discrepancy.v1", body))
                .unwrap()
                .unwrap()
        };
        let fact = mapped(&discrepancy);
        assert_eq!((fact.kind, fact.money.minor), ("exposure.over_refund", 40));
        discrepancy["contributingEffects"]
            .as_array_mut()
            .unwrap()
            .reverse();
        assert_eq!(mapped(&discrepancy).aggregate, fact.aggregate);
        discrepancy["contributingEffects"][0]["revision"] = json!("19");
        assert_ne!(mapped(&discrepancy).aggregate, fact.aggregate);
    }
}
