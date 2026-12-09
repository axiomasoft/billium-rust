use billium_core::{CurrencyCode, Money, MoneyWire, ProblemCode, decimal_i64};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub(crate) const OPS: &[&str] = &["money.parse", "money.format"];

#[derive(Deserialize)]
pub(crate) struct Step {
    op: String,
    args: Map<String, Value>,
}

#[derive(Deserialize)]
struct FormatArgs {
    #[serde(with = "decimal_i64")]
    minor: i64,
    currency: String,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum Output {
    Parsed { ok: Money },
    Formatted { ok: Formatted },
    Evidence { ok: crate::parity::Evidence },
    Error { error: Failure },
}

#[derive(Serialize)]
pub(crate) struct Formatted {
    wire: MoneyWire,
}

#[derive(Serialize)]
pub(crate) struct Failure {
    code: ProblemCode,
}

impl Step {
    pub(crate) fn execute(self, ops: &[&str]) -> Output {
        let result = if ops.contains(&self.op.as_str()) {
            self.run()
        } else {
            Err(ProblemCode::ValidationInvalid)
        };
        result.unwrap_or_else(|code| Output::Error {
            error: Failure { code },
        })
    }

    fn run(self) -> Result<Output, ProblemCode> {
        match self.op.as_str() {
            "money.parse" => {
                let wire = self
                    .args
                    .get("wire_text")
                    .and_then(Value::as_str)
                    .ok_or(ProblemCode::ValidationInvalid)?;
                Ok(Output::Parsed {
                    ok: MoneyWire::parse_legacy(wire.as_bytes())?.0,
                })
            }
            "money.format" => {
                let args: FormatArgs = serde_json::from_value(Value::Object(self.args))
                    .map_err(|_| ProblemCode::ValidationInvalid)?;
                let currency = CurrencyCode::parse(&args.currency)
                    .map_err(|_| ProblemCode::MoneyScaleInvalid)?;
                Ok(Output::Formatted {
                    ok: Formatted {
                        wire: MoneyWire(Money::new(args.minor, currency)),
                    },
                })
            }
            _ => crate::parity::run(&self.op, self.args).map(|ok| Output::Evidence { ok }),
        }
    }
}
