use jsonschema::{Resource, Validator};
use serde_json::Value;

use crate::{FactError, ProjectedFact, application, ports::FactContract};

/// Producer for v1 accounting envelopes with both pinned contracts registered locally.
pub struct FactProjector {
    producer: Validator,
    consumer: Validator,
}

impl FactProjector {
    /// Compile both contracts once at producer startup.
    pub fn new() -> Result<Self, FactError> {
        macro_rules! reference {
            ($file:literal) => {
                include_str!(concat!(
                    "../../../../contracts/reference/billium/specs/versions/0.3.0/schema/",
                    $file
                ))
            };
        }
        let mut options = jsonschema::draft202012::options();
        for resource in [
            reference!("common/defs.json"),
            reference!("common/money-wire.json"),
        ] {
            let schema: Value = serde_json::from_str(resource)?;
            let id = schema["$id"]
                .as_str()
                .ok_or_else(|| FactError::Contract("missing pinned schema ID".into()))?
                .to_owned();
            options = options.with_resource(
                id,
                Resource::from_contents(schema).map_err(|e| FactError::Contract(e.to_string()))?,
            );
        }
        let producer = options
            .build(&serde_json::from_str(reference!(
                "accounting/fact.v1.json"
            ))?)
            .map_err(|e| FactError::Contract(e.to_string()))?;
        let consumer = jsonschema::draft202012::new(&serde_json::from_str(include_str!(
            "../../../../plan/materials/schemas/finbridge-accounting-fact.v1.schema.json"
        ))?)
        .map_err(|e| FactError::Contract(e.to_string()))?;
        Ok(Self { producer, consumer })
    }

    /// Project the accounting fact fields, including assigned cursor and revision.
    /// The projector owns `schema`, `sourceFactRef`, and `digest`; omit them from the draft.
    pub fn project(&self, draft: &[u8]) -> Result<ProjectedFact, FactError> {
        application::project(self, draft)
    }
}

impl FactContract for FactProjector {
    fn validate(&self, envelope: &Value) -> Result<(), FactError> {
        for schema in [&self.producer, &self.consumer] {
            schema
                .validate(envelope)
                .map_err(|e| FactError::Contract(format!("{}: {e}", e.instance_path)))?;
        }
        Ok(())
    }
}
