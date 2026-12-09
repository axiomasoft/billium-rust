use billium_core::ProblemCode;
use billium_rating::{RatingPeriod, UsageRevision};
use billium_schedule::Component;

use super::super::receipt::unavailable;
use crate::TenantTx;

// The snapshot identifies exact admitted revisions even if the source head has since moved.
pub(in crate::adapters) async fn validate_token_overage(
    tx: &mut TenantTx,
    pin: &UsageRevision,
    component: &Component,
    period: RatingPeriod,
    (basis, normalization): (&str, &str),
) -> Result<(), ProblemCode> {
    let valid: Option<bool> = sqlx::query_scalar(
        "SELECT COALESCE(bool_and((
            f.body::jsonb->>'unit'='token'
            AND f.body::jsonb#>>'{billableStream,mode}'='normalized_net_billable'
            AND f.body::jsonb#>>'{billableStream,policy}'='exclusive_commercial_basis/1'
            AND f.body::jsonb#>>'{billableStream,commercialBasisRef}'=$3
            AND f.body::jsonb#>>'{billableStream,normalizationRef}'=$4
            AND f.attribution_snapshot::jsonb#>>'{attribution,billingAccountRef}'=$5
            AND f.attribution_snapshot::jsonb#>>'{attribution,customerRef}'=$6
            AND f.attribution_snapshot::jsonb#>>'{attribution,componentRef}'=$7
            AND f.attribution_snapshot::jsonb#>>'{attribution,agreementRef}'=$8
            AND f.attribution_snapshot::jsonb#>>'{period,start}'=$9
            AND f.attribution_snapshot::jsonb#>>'{period,end}'=$10
         ) IS TRUE), false)
         FROM billium_usage_aggregate a
         CROSS JOIN LATERAL jsonb_to_recordset(a.body::jsonb#>'{content,members}')
            AS m(source text, \"factId\" text, revision bigint, \"factDigest\" text)
         LEFT JOIN billium_usage_fact f
            ON f.source=m.source AND f.fact_id=m.\"factId\" AND f.revision=m.revision
            AND f.body::jsonb->>'digest'=m.\"factDigest\"
         WHERE a.id=$1 AND a.body::jsonb->>'snapshotDigest'=$2",
    )
    .bind(pin.snapshot_ref.as_str())
    .bind(&pin.snapshot_digest)
    .bind(basis)
    .bind(normalization)
    .bind(&component.billing_account_ref)
    .bind(&component.customer_ref)
    .bind(&component.component_ref)
    .bind(&component.agreement_ref)
    .bind(period.start.to_string())
    .bind(period.end.to_string())
    .fetch_optional(tx.conn())
    .await
    .map_err(unavailable)?;
    if valid != Some(true) {
        return Err(ProblemCode::UsageConflict);
    }
    Ok(())
}
