use crate::{FiscalPolicy, FiscalReceiptKind};
use billium_core::{Money, PrefixedUlid, ProblemCode, scan_json_strict};
use serde::{Deserialize, Serialize};

/// Fiscal operations that change only local state.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum FiscalCommand {
    /// Install a policy revision.
    Configure(FiscalPolicy),
    /// Derive the intent from a confirmed execution attempt.
    Prepare(PrefixedUlid),
    /// Prepare a separate correction of a registered receipt.
    Correct(CorrectFiscal),
    /// Apply a host-attested receipt from the original external executor.
    Project(ProjectFiscal),
}

/// Explicit correction of the original registered receipt.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CorrectFiscal {
    /// Original intent ID.
    pub parent_ref: PrefixedUlid,
    /// Stable positive revision of the original receipt.
    pub revision: u32,
    /// Exact correction amount.
    pub money: Money,
    /// Operator reason.
    pub reason: String,
}

/// Authenticated external owner evidence for an embedded cash effect.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectFiscal {
    /// Cash attempt being projected.
    pub attempt_ref: PrefixedUlid,
    /// Amount independently verified in the external receipt.
    pub money: Money,
    /// Stable receipt reference of the original executor.
    pub receipt_ref: String,
    /// Host-verified external evidence.
    pub evidence_ref: String,
}

/// Fiscal SPI work. Each claim and its outcome have independent command IDs.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "operation",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum FiscalWork {
    /// Register a newly prepared intent once.
    Register(PrefixedUlid),
    /// Claim one due lookup in this namespace and reconcile with the original driver.
    LookupDue,
    /// Verify scoped archived callback bytes against the original intent.
    Callback {
        /// Frozen fiscal intent ID.
        intent_ref: PrefixedUlid,
        /// Immutable archive identity.
        archive_ref: String,
    },
}

/// Donor storage keys. The external key is independent of command and lease IDs.
pub fn fiscal_reference(
    external: bool,
    scope: (&str, &str, &str),
    effect: &PrefixedUlid,
    kind: FiscalReceiptKind,
    revision: u32,
) -> Result<String, ProblemCode> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Identity<'a> {
        schema: &'static str,
        installation_ref: &'a str,
        seller_ref: &'a str,
        environment: &'a str,
        economic_effect_ref: &'a PrefixedUlid,
        receipt_kind: FiscalReceiptKind,
        correction_revision: u32,
    }
    let (schema, prefix) = if external {
        ("billium.fiscal.external-id.v1", "fext")
    } else {
        ("billium.fiscal.intent-ref.v1", "fint")
    };
    let body = billium_platform::JsonObject::encode(&Identity {
        schema,
        installation_ref: scope.0,
        seller_ref: scope.1,
        environment: scope.2,
        economic_effect_ref: effect,
        receipt_kind: kind,
        correction_revision: revision,
    })?;
    let digest = scan_json_strict(body.canonical()?.as_bytes())
        .and_then(|document| document.envelope_digest("digest"))
        .map_err(|_| ProblemCode::ValidationInvalid)?;
    Ok(format!("{prefix}:{}", &digest[7..55]))
}

/// Dispatch or reconcile fiscal work through the fiscal command bus.
pub struct RunFiscal {
    /// Claim request and trusted time.
    pub command: crate::ExecutionCommand<FiscalWork>,
    /// Candidate identity for the persisted driver outcome.
    pub outcome_id: PrefixedUlid,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FiscalOperation, PaymentAction};

    #[test]
    fn only_cash_actions_have_a_receipt_direction() {
        for action in [
            PaymentAction::Authorize,
            PaymentAction::Void,
            PaymentAction::Cancel,
        ] {
            assert_eq!(FiscalOperation::from_payment(action), None);
        }
        assert_eq!(
            FiscalOperation::from_payment(PaymentAction::Capture),
            Some(FiscalOperation::Capture)
        );
        assert_eq!(
            FiscalOperation::from_payment(PaymentAction::Refund),
            Some(FiscalOperation::Refund)
        );
    }

    #[test]
    fn external_id_uses_donor_jcs_identity() {
        let effect = PrefixedUlid::parse("att_00000000000000000000000000").unwrap();
        let scope = ("inst", "seller-a", "test");
        assert_eq!(
            fiscal_reference(true, scope, &effect, FiscalReceiptKind::Sale, 0).unwrap(),
            "fext:2d81451cc1d318bebc7faf35f0ce752c4ffb0a0cb62db293"
        );
    }
}
