use billium_core::{BusinessDate, DecimalId, Money, PrefixedUlid, UtcTimestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::{
    CommitmentBasis, Decimal, PriceKey, PriceVersion, ProrationFraction, ProrationPolicy,
    RatingPeriod,
};

/// Identity and source revision of a billable occurrence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RatingOccurrence {
    /// Stable schedule occurrence identity.
    pub occurrence_ref: String,
    /// Billing account receiving the charge.
    pub billing_account_ref: String,
    /// Agreement owning the occurrence.
    pub agreement_ref: String,
    /// Agreement edition selected by the source.
    pub agreement_revision: DecimalId,
    /// Period identity used by commitments.
    pub period_ref: String,
    /// Original rating window.
    pub period: RatingPeriod,
    /// Digest supplied by the occurrence owner for its immutable revision.
    pub source_digest: String,
    /// Proration terms selected for the occurrence.
    pub proration: ProrationPolicy,
}

/// Tax treatment supplied by the resolver.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxMode {
    /// Add tax to the priced subtotal.
    Exclusive,
    /// Extract tax from the priced subtotal.
    Inclusive,
    /// Explicit resolver evidence that tax is absent.
    NoneDeclared,
}

/// Order of rounding and tax calculation as selected by the source terms.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundingStage {
    /// Use the rounded and prorated subtotal as the tax base.
    BeforeTax,
    /// Retain the exact decimal and proration fraction for the tax base.
    AfterTax,
}

/// Billing-time evidence from the tax resolver, retained with its original rate.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaxSnapshot {
    /// Immutable snapshot identity.
    pub snapshot_ref: String,
    /// Resolver's treatment of the priced subtotal.
    pub mode: TaxMode,
    /// Jurisdiction reported by the resolver.
    pub jurisdiction: String,
    /// Classification reported by the resolver.
    pub tax_code: String,
    /// Exact rate in ratio notation, e.g. 0.2.
    pub rate: Decimal,
    /// Date on which the rule applies.
    pub effective_date: BusinessDate,
    /// Tax point of the original transaction.
    pub tax_point: UtcTimestamp,
    /// Required for explicitly untaxed pricing.
    pub no_tax_reason: Option<String>,
    /// Resolver identity.
    pub resolver: String,
    /// Immutable resolver version.
    pub resolver_version: String,
    /// Digest of the resolver inputs.
    pub input_digest: String,
    /// Digest of the resolver evidence.
    pub evidence_digest: String,
}

/// Exact aggregate revision selected for a metered component.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsageRevision {
    /// Identity of the immutable usage snapshot.
    pub snapshot_ref: PrefixedUlid,
    /// Exact canonical digest expected by the caller.
    pub snapshot_digest: String,
    /// Exact group selected for this component.
    pub group: BTreeMap<String, String>,
}

/// Source pins for a rating line. The adapter resolves matching price and usage revisions.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RatingComponent {
    /// Unique component within the occurrence.
    pub component_ref: String,
    /// Published price identity and edition.
    pub price: PriceKey,
    /// Metered evidence. Fixed occurrences omit it.
    pub usage: Option<UsageRevision>,
    /// Resolved tax evidence pinned by the caller.
    pub tax: TaxSnapshot,
    /// Order of the two rounding stages.
    pub rounding_stage: RoundingStage,
    /// Period-final commitment evidence when required by the price.
    pub commitment_basis: Option<CommitmentBasis>,
}

/// Quantity and completeness evidence resolved from the immutable usage snapshot.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FrozenUsage {
    /// Snapshot identity, digest and group.
    pub source: UsageRevision,
    /// Revision within the aggregate series.
    pub revision: DecimalId,
    /// Metric identity.
    pub metric_ref: String,
    /// Exact source metric version.
    pub metric_version: String,
    /// Completeness frontier captured at aggregation time.
    pub frontier_digest: String,
    /// Exact source quantity.
    pub quantity: Decimal,
}

/// Frozen inputs needed to rerun one line.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FrozenComponent {
    /// Original requested pins.
    pub input: RatingComponent,
    /// Immutable terms read through the pricing store.
    pub price: PriceVersion,
    /// Original quantity and completeness frontier, if metered.
    pub usage: Option<FrozenUsage>,
}

/// Full original inputs to a rating run.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FrozenBasis {
    /// Seller scope of the economic input.
    pub seller_ref: String,
    /// Environment scope of the economic input.
    pub environment: String,
    /// Original occurrence and period.
    pub occurrence: RatingOccurrence,
    /// Original resolved proration ratio.
    pub fraction: ProrationFraction,
    /// Components in stable component reference order.
    pub components: Vec<FrozenComponent>,
}

/// Exact money after rounding and allocating tax.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RatedMoney {
    /// Net money.
    pub net: Money,
    /// Tax money.
    pub tax: Money,
    /// Gross money.
    pub gross: Money,
}

impl RatedMoney {
    pub(crate) fn checked_add(self, other: Self) -> Result<Self, billium_core::MoneyError> {
        Ok(Self {
            net: self.net.checked_add(other.net)?,
            tax: self.tax.checked_add(other.tax)?,
            gross: self.gross.checked_add(other.gross)?,
        })
    }
}

/// One deterministic line of a run.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RatedLine {
    /// Joins the output to the component's frozen inputs.
    pub component_ref: String,
    /// Converted quantity after applying the price's increment.
    pub billable_quantity: Decimal,
    /// Exact priced amount before tax, proration and minor-unit rounding.
    /// Calculated products can carry more precision than a pricing input.
    pub priced_amount: String,
    /// Allocated net, tax and gross amounts.
    pub money: RatedMoney,
    /// Minor units awarded above the floor quota to net (inclusive) or tax (exclusive).
    pub residual: Money,
}

/// Deterministic rating output suitable for booking and replay.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RatedResult {
    /// Rated lines in stable component reference order.
    pub lines: Vec<RatedLine>,
    /// Sum of all line amounts.
    pub totals: RatedMoney,
}

/// Persisted run, frozen basis, and output for one occurrence booking.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RatingRun {
    /// Stable run and basis identity.
    pub run_ref: PrefixedUlid,
    /// Canonical digest of the frozen basis.
    pub basis_digest: String,
    /// Canonical digest of the basis digest and calculated result.
    pub rated_digest: String,
    /// Original price, usage, calendar and tax evidence.
    pub basis: FrozenBasis,
    /// Frozen rated output.
    pub result: RatedResult,
}
