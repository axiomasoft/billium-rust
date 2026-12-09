use billium_core::{DecimalId, ProblemCode};
use serde::Deserialize;

/// Exclusive lower bound and maximum number of committed envelopes to read.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadFacts {
    /// Zero starts the stream. Positive positions are stored BIGINT cursors.
    #[serde(with = "billium_core::decimal_i64")]
    pub after_cursor: i64,
    /// Mandatory bound, from one to one hundred inclusive.
    pub limit: u16,
}

impl ReadFacts {
    /// Enforce the same bounds on both HTTP and embedded calls.
    pub fn validate(self) -> Result<Self, ProblemCode> {
        if self.after_cursor < 0 || !(1..=100).contains(&self.limit) {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(self)
    }
}

/// Committed canonical envelope bytes, ordered by cursor.
pub struct FactPage {
    /// Last returned cursor, or the requested lower bound for an empty page.
    pub through: i64,
    /// Each element is one complete stored RFC 8785 envelope.
    pub envelopes: Vec<Vec<u8>>,
}

/// A subscriber acknowledges this inclusive, committed position.
pub struct AckFacts {
    /// Stable host-admitted subscriber identity, independent of key rotation.
    pub subscriber: String,
    /// A positive position observed by the consumer.
    pub through: DecimalId,
}

/// Highest committed position visible in the authorized seller scope.
pub struct FactWatermark;

/// Recover the accounting projection of an immutable outbox event in the seller's recovery session.
pub struct BackfillAccountingEvent(pub billium_core::PrefixedUlid);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_and_page_bounds() {
        for (cursor, limit, valid) in [
            ("0", 1, true),
            ("9223372036854775807", 100, true),
            ("-1", 1, false),
            ("01", 1, false),
            ("0", 0, false),
            ("0", 101, false),
        ] {
            let input = serde_json::json!({"afterCursor":cursor,"limit":limit});
            assert_eq!(
                serde_json::from_value::<ReadFacts>(input)
                    .ok()
                    .and_then(|q| q.validate().ok())
                    .is_some(),
                valid
            );
        }
    }
}
