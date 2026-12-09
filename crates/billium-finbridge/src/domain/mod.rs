pub(crate) mod balance;
pub(crate) mod export;
use billium_core::{BusinessDate, DateRange, DecimalId, JcsError, MoneyWire, UtcTimestamp};
use serde::Deserialize;
use thiserror::Error;

/// AR events exported by the accounting fact v1 contract.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
pub enum FactType {
    /// Confirmed incoming money.
    #[serde(rename = "payment.captured")]
    PaymentCaptured,
    /// Confirmed outgoing refund.
    #[serde(rename = "refund.succeeded")]
    RefundSucceeded,
    /// Issued receivable.
    #[serde(rename = "invoice.issued")]
    InvoiceIssued,
    /// Credit against an existing receivable.
    #[serde(rename = "credit_note.issued")]
    CreditNoteIssued,
    /// Documented receivable write-off.
    #[serde(rename = "write_off.recorded")]
    WriteOffRecorded,
    /// Noncash allocation of a payment.
    #[serde(rename = "allocation.applied")]
    AllocationApplied,
    /// Reversal of an allocation.
    #[serde(rename = "allocation.reversed")]
    AllocationReversed,
    /// Excess refund evidence.
    #[serde(rename = "exposure.over_refund")]
    ExposureOverRefund,
    /// Excess capture evidence.
    #[serde(rename = "exposure.over_capture")]
    ExposureOverCapture,
    /// Discrepancy with an independent evidence basis.
    #[serde(rename = "exposure.discrepancy")]
    ExposureDiscrepancy,
}

/// A malformed draft, failed contract invariant, or schema registration error.
#[derive(Debug, Error)]
pub enum FactError {
    /// Strict JSON or canonicalization failure.
    #[error(transparent)]
    Jcs(#[from] JcsError),
    /// Invalid typed field.
    #[error(transparent)]
    Field(#[from] serde_json::Error),
    /// Domain or wire contract violation.
    #[error("{0}")]
    Contract(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SettlementChannel {
    BankWire,
    CardAcquiring,
    Sbp,
    None,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum RevenuePolicy {
    ImmediateOnIssue,
    #[serde(rename = "UPFRONT_ACT_DEFERRED_98_01")]
    Deferred,
    NotApplicable,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServicePeriod {
    start_date: BusinessDate,
    end_date: BusinessDate,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettledAdvance {
    #[serde(rename = "docDate")]
    _doc_date: BusinessDate,
    #[serde(rename = "settledGrossMinor")]
    _settled_gross_minor: DecimalId,
}

// The closed wire schemas validate all members. Parse the fields that also
// have billing invariants, retaining the original document for transport JCS.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Draft {
    pub(crate) fact_type: FactType,
    #[serde(deserialize_with = "MoneyWire::deserialize_finbridge")]
    pub(crate) money: MoneyWire,
    original_fact_ref: Option<String>,
    settlement_channel: Option<SettlementChannel>,
    revenue_recognition_policy: Option<RevenuePolicy>,
    service_period: Option<ServicePeriod>,
    #[serde(rename = "settledAdvanceRefs")]
    _settled_advance_refs: Option<Vec<SettledAdvance>>,
    #[serde(rename = "cursorSeq")]
    _cursor: DecimalId,
    #[serde(rename = "billiumLegalDocId")]
    _document: Option<DecimalId>,
    #[serde(rename = "economicDate")]
    _date: BusinessDate,
    #[serde(rename = "occurredAt")]
    _occurred: UtcTimestamp,
}

impl Draft {
    pub(crate) fn validate(&self) -> Result<(), FactError> {
        use FactType::*;
        let invalid = |msg: &str| FactError::Contract(msg.to_owned());
        if matches!(
            self.fact_type,
            RefundSucceeded | CreditNoteIssued | AllocationReversed
        ) && self.original_fact_ref.is_none()
        {
            return Err(invalid("originalFactRef required for a linked fact"));
        }
        let cash_channel = matches!(
            self.settlement_channel,
            Some(
                SettlementChannel::BankWire
                    | SettlementChannel::CardAcquiring
                    | SettlementChannel::Sbp
            )
        );
        if (cash_channel
            && matches!(
                self.fact_type,
                InvoiceIssued
                    | CreditNoteIssued
                    | WriteOffRecorded
                    | AllocationApplied
                    | AllocationReversed
            ))
            || (matches!(self.settlement_channel, Some(SettlementChannel::None))
                && matches!(self.fact_type, PaymentCaptured | RefundSucceeded))
        {
            return Err(invalid("settlementChannel conflicts with factType"));
        }
        if let Some(period) = &self.service_period {
            DateRange::new(period.start_date, period.end_date)
                .map_err(|e| FactError::Contract(e.to_string()))?;
        } else if self.revenue_recognition_policy == Some(RevenuePolicy::Deferred) {
            return Err(invalid("deferred recognition requires servicePeriod"));
        }
        Ok(())
    }
}
