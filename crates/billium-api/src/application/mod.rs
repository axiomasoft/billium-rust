use crate::LedgerHost;
use billium_core::{ProblemCode, ProblemDetails, UtcTimestamp, scan_json_strict};
use billium_ledger::{PaymentObservationCommand, PaymentObservationResult};
use billium_platform::{OpaqueReceipt, ReceiptResult};
use billium_ports::{CommandBus, SemanticQuery};
use billium_store_pg::{
    CheckLedgerAdmission, ObservationContext, PaymentObservationContext, PgPaymentObservations,
    ReadLedgerPayment, ReadReallocationReceipt,
};
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) const BODY_LIMIT: usize = 65_536;
pub(crate) const DEPTH_LIMIT: usize = 32;
const OLD_HASH: &str = "sha256:224975f07c97b8793498f4aec142bdd4aa2be29c3bded382853d0b7fa845a0ad";
const CURRENT_HASH: &str =
    "sha256:df22020ea1cd1761b84d9260ba733483ecce9bc6c6fa293f36b7fdf6b32e4147";

pub(crate) fn digest(mut body: Value) -> Result<Value, ProblemCode> {
    body["digest"] = json!(
        scan_json_strict(body.to_string().as_bytes())
            .and_then(|d| d.envelope_digest("digest"))
            .map_err(|_| ProblemCode::LookupUnavailable)?
    );
    Ok(body)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selector {
    payment_ref: String,
    source_authority: Option<String>,
}

impl LedgerHost {
    pub(crate) fn envelope(&self, schema: &str, mut fields: Value) -> Result<Value, ProblemCode> {
        let (_, installation, seller, environment) = self.context.financial.scope.parts();
        fields["schema"] = json!(schema);
        fields["installationRef"] = json!(installation);
        fields["sellerRef"] = json!(seller);
        fields["environment"] = json!(environment);
        digest(fields)
    }

    pub(crate) async fn ready(&self) -> Result<(), ProblemDetails> {
        self.store
            .execute(&self.context.financial, CheckLedgerAdmission)
            .await
    }

    pub(crate) async fn capabilities(&self, v2: bool) -> Result<Value, ProblemDetails> {
        self.ready().await?;
        let (_, installation, _, environment) = self.context.financial.scope.parts();
        let mut body = json!({"schema":if v2 {"billium.capabilities.v2"} else {"billium.capabilities.v1"},
            "installationRef":installation,"environment":environment,"specRevision":if v2 {"2027-01"} else {"2026-10"},
            "specHash":if v2 {CURRENT_HASH} else {OLD_HASH},"serverApiVersion":"1",
            "acceptedCommandSchemas":["payment.observation.v1","billium.query.v1","receipt.find.v1"],
            "producedResponseSchemas":["ledger.allocation_receipt.v1","ledger.observation_custody.v1","ledger.payment_status.v1","receipt.find.v1"],
            "eventSchemas":[],"enabledModules":[{"module":"platform","apiVersion":"1.0.0"},{"module":"ledger","apiVersion":"1.0.0"}],
            "moduleApiVersions":{"platform":"1.0.0","ledger":"1.0.0"},"catalogs":[],"selectionMode":"explicit",
            "features":{"charge":false,"refund":false,"find":false,"receipt":true,"document":false,"execution":false},
            "effects":{"sale":false,"authorize":false,"capture":false,"voidAuthorization":false,"cancel":false},
            "limits":{"maxBodyBytes":BODY_LIMIT,"maxDepth":DEPTH_LIMIT},"lookupCompletenessPolicyRef":"BC-ENV-16"});
        if v2 {
            body["supportedSpecRevisions"] =
                json!([{"revision":"2027-01","specHash":CURRENT_HASH}]);
            for name in [
                "supportedUnits",
                "usageIngressSchemas",
                "ratingStrategyVersions",
            ] {
                body[name] = json!([]);
            }
        }
        Ok(body)
    }

    pub(crate) async fn query(&self, body: &Value) -> Result<Value, ProblemDetails> {
        if body["query"] != "paymentStatus" {
            return Err(ProblemCode::SchemaUnsupported.into());
        }
        let selector: Selector = serde_json::from_value(body["selector"].clone())
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        if selector
            .source_authority
            .as_ref()
            .is_some_and(|s| s != &self.context.grant.source)
        {
            return Err(ProblemCode::AuthDenied.into());
        }
        let status = self
            .store
            .execute(&self.context, ReadLedgerPayment(selector.payment_ref))
            .await?;
        Ok(self.envelope("ledger.payment_status.v1", json!({"result":status}))?)
    }

    async fn allocation(
        &self,
        reference: &str,
        candidate: Option<&str>,
    ) -> Result<Value, ProblemDetails> {
        let receipt = self
            .store
            .execute(
                &self.context.financial.scope,
                OpaqueReceipt::new("ledger.observation_custody.v1", reference)?,
            )
            .await?
            .ok_or(ProblemCode::LookupUnavailable)?;
        let ReceiptResult::Accepted { body, .. } = receipt.result else {
            return Err(ProblemCode::LookupUnavailable.into());
        };
        Ok(self.envelope(
            "ledger.allocation_receipt.v1",
            json!({"receiptRef":reference,"kind":"observation","body":body,
            "replayed":candidate.is_some_and(|id| id[4..]!=receipt.id.as_str()[4..])}),
        )?)
    }

    pub(crate) async fn receipt(&self, body: &Value) -> Result<Value, ProblemDetails> {
        let reference = body["receiptRef"]
            .as_str()
            .ok_or(ProblemCode::ValidationInvalid)?;
        let allocation = if reference.starts_with("reallocation:") {
            let Some(ReceiptResult::Accepted { body, .. }) = self
                .store
                .execute(&self.context, ReadReallocationReceipt(reference.into()))
                .await?
            else {
                return Err(ProblemCode::LookupUnavailable.into());
            };
            self.envelope(
                "ledger.allocation_receipt.v1",
                json!({
                    "receiptRef":reference,"kind":"reallocation","body":body,"replayed":false
                }),
            )?
        } else {
            self.allocation(reference, None).await?
        };
        Ok(self.envelope("receipt.find.v1",json!({"receiptRef":reference,"status":"found","receiptSchema":"ledger.allocation_receipt.v1","body":allocation}))?)
    }

    pub(crate) async fn observe(
        &self,
        bytes: String,
        key: &str,
        now: UtcTimestamp,
    ) -> Result<(u16, Value), ProblemDetails> {
        self.ready().await?;
        let bus = PgPaymentObservations::new(self.store.clone(), now, vec!["feed".into()])?;
        let ctx = PaymentObservationContext {
            stream: ObservationContext {
                financial: self.context.financial.clone(),
                grant: self.context.grant.clone(),
            },
            proof: None,
        };
        let result = bus
            .dispatch(&ctx, key, PaymentObservationCommand::Receive { bytes })
            .await?;
        Ok(match result {
            PaymentObservationResult::Applied(reference) => {
                (200, self.allocation(&reference, Some(key)).await?)
            }
            PaymentObservationResult::Parked(body) => (
                202,
                serde_json::to_value(body).map_err(|_| ProblemCode::LookupUnavailable)?,
            ),
            PaymentObservationResult::Drained(_) => {
                return Err(ProblemCode::LookupUnavailable.into());
            }
        })
    }
}
