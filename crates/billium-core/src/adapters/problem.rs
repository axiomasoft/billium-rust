use serde::Serialize;

use crate::{ProblemCode, ProblemPolicy};

/// Field-level validation diagnostic, using the AiFina RFC 9457 extension shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProblemViolation {
    /// JSON field path or semantic location.
    pub field: String,
    /// Machine-readable violation code.
    pub code: String,
    /// Human-readable diagnostic.
    pub message: String,
}

/// Billium RFC 9457 response for `application/problem+json`.
pub type ProblemDetails = Box<ProblemBody>;

/// The default body matches the pinned PHP server's ProblemResponse::from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProblemBody {
    code: ProblemCode,
    #[serde(flatten)]
    policy: ProblemPolicy,
    /// Human-readable summary, initially the registered code.
    pub title: String,
    /// Optional URI reference identifying the problem type.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub problem_type: Option<String>,
    /// Optional occurrence-specific diagnostic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Optional URI identifying this occurrence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    /// Optional remediation hint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Field-level details when validation fails.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<ProblemViolation>,
}

impl From<ProblemCode> for ProblemDetails {
    fn from(code: ProblemCode) -> Self {
        Box::new(ProblemBody {
            code,
            policy: code.policy(),
            title: code.to_string(),
            problem_type: None,
            detail: None,
            instance: None,
            hint: None,
            violations: Vec::new(),
        })
    }
}

impl ProblemBody {
    /// Registered code governing the transport status and retry policy.
    pub const fn code(&self) -> ProblemCode {
        self.code
    }
}
