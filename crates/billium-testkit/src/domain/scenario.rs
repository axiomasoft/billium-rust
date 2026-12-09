use billium_core::{MonotonicUlidGenerator, PrefixedUlid, UlidError, UtcTimestamp};

/// Replayable clock and ID stream owned by one test scenario.
#[derive(Debug)]
pub struct Scenario {
    now: UtcTimestamp,
    ids: MonotonicUlidGenerator,
}

impl Scenario {
    /// Start a fresh ID sequence at the given wire timestamp.
    pub fn new(now: UtcTimestamp) -> Self {
        Self {
            now,
            ids: MonotonicUlidGenerator::default(),
        }
    }

    /// The instant to inject into a command or query.
    pub fn now(&self) -> UtcTimestamp {
        self.now
    }

    /// Advance or rewind the test clock while retaining ID ordering.
    pub fn set_time(&mut self, now: UtcTimestamp) {
        self.now = now;
    }

    /// Generate a prefixed ULID using the test clock and deterministic entropy.
    pub fn next_id(&mut self, prefix: &str) -> Result<PrefixedUlid, UlidError> {
        let millis = self
            .now
            .inner()
            .as_millisecond()
            .try_into()
            .map_err(|_| UlidError::TimestampOverflow)?;
        self.ids.generate(prefix, millis, 0, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_uses_the_same_clock_and_ordered_ids() {
        let epoch = UtcTimestamp::parse("1970-01-01T00:00:00Z").expect("fixed time");
        for _ in 0..2 {
            let mut scenario = Scenario::new(epoch);
            assert_eq!(scenario.now(), epoch);
            assert_eq!(
                scenario.next_id("cmd").expect("first").as_str(),
                "cmd_00000000000000000000000000"
            );
            assert_eq!(
                scenario.next_id("cmd").expect("second").as_str(),
                "cmd_00000000000000000000000001"
            );
            scenario.set_time(UtcTimestamp::parse("1970-01-01T00:00:01Z").expect("next second"));
            assert_eq!(
                scenario.next_id("cmd").expect("later").as_str(),
                "cmd_00000000Z80000000000000000"
            );
        }
    }
}
