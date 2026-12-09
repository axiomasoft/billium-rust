use super::*;
use billium_core::ProblemCode;
use billium_ledger::ReadPaymentStatus;
use billium_store_pg::{InboxQuery, PgInbox, PgStore};

fn signed_body(mut body: Value) -> Result<String, Box<dyn Error>> {
    body["contentDigest"] =
        json!(scan_json_strict(body.to_string().as_bytes())?.envelope_digest("contentDigest")?);
    Ok(JsonObject::encode(&body)?.canonical()?)
}

pub(super) async fn retained_cash(
    store: &PgStore,
    bus: &PgPaymentObservations,
    ctx: &mut PaymentObservationContext,
) -> Result<(), Box<dyn Error>> {
    let source = ctx.stream.grant.source.clone();
    let raw = GAP.lines().next().ok_or("missing opening payment")?;
    let mut body: Value = serde_json::from_str(raw)?;
    body["evidenceRef"] = "changed".into();
    let conflict = signed_body(body.clone())?;
    let receive_command = |bytes: String| PaymentObservationCommand::Receive { bytes };
    ctx.proof = Some(ObservationProof {
        content_digest: scan_json_strict(conflict.as_bytes())?.envelope_digest("contentDigest")?,
        proof_digest: format!("sha256:{:064x}", 7),
    });
    let candidate = PrefixedUlid::from_parts("ibx", 0, 0, 70)?;
    assert_eq!(
        bus.dispatch(ctx, candidate.as_str(), receive_command(conflict))
            .await
            .err(),
        Some(ProblemCode::ObservationConflict.into())
    );
    assert_eq!(
        bus.dispatch(ctx, candidate.as_str(), receive_command(raw.into()))
            .await
            .err(),
        Some(ProblemCode::AuthDenied.into())
    );
    let inbox = PgInbox::new(store.clone(), ());
    let original = || {
        Ok::<_, Box<dyn Error>>(InboxQuery::Message(PrefixedUlid::from_parts(
            "ibx", 0, 0, 1,
        )?))
    };
    assert_eq!(
        inbox
            .execute(&ctx.stream, original()?)
            .await
            .map_err(|p| p.title)?
            .as_deref(),
        Some(raw)
    );
    let origin = ctx.stream.grant.origin.as_mut().ok_or("missing owner")?;
    origin.owner = "owner-2".into();
    assert!(
        inbox
            .execute(&ctx.stream, original()?)
            .await
            .map_err(|p| p.title)?
            .is_none()
    );
    ctx.stream
        .grant
        .origin
        .as_mut()
        .ok_or("missing owner")?
        .owner = "owner-1".into();
    ctx.stream.grant.lineage = "L2".into();
    assert!(
        inbox
            .execute(&ctx.stream, original()?)
            .await
            .map_err(|p| p.title)?
            .is_none()
    );
    body["sourceLineage"] = "L2".into();
    let rebound = signed_body(body.clone())?;
    ctx.proof = Some(ObservationProof {
        content_digest: scan_json_strict(rebound.as_bytes())?.envelope_digest("contentDigest")?,
        proof_digest: format!("sha256:{:064x}", 71),
    });
    assert_eq!(
        bus.dispatch(ctx, candidate.as_str(), receive_command(rebound))
            .await
            .err(),
        Some(ProblemCode::ReferenceUnknown.into())
    );
    ctx.stream.grant.partition = "part-2".into();
    body["partitionRef"] = "part-2".into();
    for (index, (captured, refunded, reason, over_capture, over_refund)) in [
        ("110.00", "0.00", "over_capture", 1000, 0),
        ("110.00", "120.00", "over_refund", 1000, 1000),
        ("120.00", "120.00", "source_reported", 2000, 0),
    ]
    .into_iter()
    .enumerate()
    {
        let seq = i64::try_from(index)? + 1;
        body["sourceLineage"] = "L2".into();
        body["sourceSequence"] = seq.into();
        body["operationRevision"] = (seq + 3).into();
        body["eventId"] = format!("01JBX5Q0Z8M3N4P7R9S3{seq:06}").into();
        body["capturedTotal"]["amount"] = captured.into();
        body["refundedTotal"]["amount"] = refunded.into();
        if reason == "source_reported" {
            body["discrepancy"] =
                json!({"discrepancyRef":"provider-review","kind":"unconfirmed","revision":1});
        }
        let bytes = signed_body(body.clone())?;
        let got = receive(bus, ctx, 80 + u64::try_from(index)?, &bytes).await?;
        assert!(matches!(got, PaymentObservationResult::Applied(_)));
        let read = ReadPaymentStatus {
            source_authority: source.clone(),
            operation_ref: "op-1".into(),
        };
        let funds = store
            .execute(&ctx.stream.financial.scope, read)
            .await
            .map_err(|p| p.title)?;
        assert_eq!(funds.discrepancy.as_deref(), Some(reason));
        assert_eq!(
            (funds.over_captured.minor, funds.over_refunded.minor),
            (over_capture, over_refund)
        );
        assert_eq!(
            (
                funds.captured.minor,
                funds.refunded.minor,
                funds.spendable()?.minor
            ),
            (5000, 0, 0)
        );
    }
    let seller = TenantScope::new(support::TENANT, "inst-test", "seller-b", "test")?;
    let mut other = PaymentObservationContext {
        stream: ObservationContext {
            financial: ledger_fixture::context(&seller)?,
            grant: ctx.stream.grant.clone(),
        },
        proof: None,
    };
    let mut body: Value = serde_json::from_str(raw)?;
    body["sellerRef"] = "seller-b".into();
    body["partitionRef"] = "part-2".into();
    body["sourceLineage"] = "L2".into();
    body["capturedTotal"]["amount"] = "0.01".into();
    receive(bus, &mut other, 90, &signed_body(body)?).await?;
    let read = ReadPaymentStatus {
        source_authority: source,
        operation_ref: "op-1".into(),
    };
    assert_eq!(
        store
            .execute(&seller, read)
            .await
            .map_err(|p| p.title)?
            .spendable()?
            .minor,
        1
    );
    ctx.stream.grant.lineage = "L1".into();
    ctx.stream.grant.partition = "part-1".into();
    assert_eq!(
        inbox
            .execute(&ctx.stream, original()?)
            .await
            .map_err(|p| p.title)?
            .as_deref(),
        Some(raw)
    );
    Ok(())
}

pub(super) async fn refund_basis(
    store: &PgStore,
    bus: &PgPaymentObservations,
    ctx: &mut PaymentObservationContext,
    at: UtcTimestamp,
) -> Result<(), Box<dyn Error>> {
    let lines: Vec<_> = REFUND.lines().collect();
    let job = PgFinancialRunner::new(store.clone(), RefundReconciler::new(at));
    for (index, (line, expected, actual, recorded, resolved)) in [
        (lines[1], 4000, 3000, true, 0),
        (lines[0], 4000, 4000, false, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let mut body: Value = serde_json::from_str(line)?;
        body["sourceAuthority"] = ctx.stream.grant.source.clone().into();
        body["sourceSequence"] = (3 + index).into();
        body["eventId"] = format!("01JBX5Q0Z8M3N4P7R9S4{index:06}").into();
        body["operationRevision"] = 2.into();
        if index == 0 {
            body["refundedTotal"]["amount"] = "40.00".into();
        } else {
            body["capturedTotal"]["amount"] = "40.00".into();
        }
        receive(bus, ctx, 100 + u64::try_from(index)?, &signed_body(body)?).await?;
        let req = ReconcileRefunds {
            source_authority: ctx.stream.grant.source.clone(),
            payment_ref: "op-1".into(),
            received_through: at,
        };
        let receipt = job
            .dispatch(
                &ctx.stream.financial,
                &format!("compare-{index}"),
                prepare_command(ledger_fixture::id(110 + u64::try_from(index)?)?, &req)?,
            )
            .await
            .map_err(|p| p.title)?;
        let result: Value = ledger_fixture::accepted(&receipt)?.decode()?;
        assert_eq!(result["expected_minor"], expected.to_string());
        assert_eq!(result["actual_minor"], actual.to_string());
        assert_eq!(result["recorded"], recorded);
        assert_eq!(result["resolved"], resolved);
    }
    let mut tx = store.begin_read(&ctx.stream.financial.scope).await?;
    let counts:(i64,i64,i64)=sqlx::query_as("SELECT count(*),count(DISTINCT basis_digest),count(resolved_by) FROM billium_refund_comparison")
        .fetch_one(tx.conn()).await?;
    assert_eq!(counts, (3, 3, 1));
    tx.commit().await?;
    Ok(())
}
