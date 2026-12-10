//! Zero-skip check over a captured `cargo test` log, ported from AiFina's `aifina-ci zero-skip`.
//!
//! A shard passes only when it ran at least one test, ignored none and every integration
//! test target ran at least one test. The last rule catches a `tests/*.rs` file whose tests
//! were all compiled out (a missing feature or `cfg`), which libtest reports as a green
//! `0 passed` suite.

/// Totals of one `cargo test` log.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) passed: u64,
    pub(crate) failed: u64,
    pub(crate) ignored: u64,
    pub(crate) suites: u64,
    pub(crate) filtered: u64,
}

/// Checks a `cargo test` log and returns its totals, or every violation found.
pub(crate) fn check_report(log: &str) -> Result<Summary, Vec<String>> {
    let mut summary = Summary::default();
    let mut violations = Vec::new();
    let mut target: Option<String> = None;
    for raw in log.lines() {
        let line = strip_ansi(raw);
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Running ") {
            target = Some(rest.split(" (").next().unwrap_or(rest).to_owned());
        } else if line.starts_with("Doc-tests ") {
            target = None;
        } else if let Some(counts) = line.strip_prefix("test result: ") {
            let Some(result) = parse_counts(counts) else {
                violations.push(format!("unparsed summary line `{line}`"));
                continue;
            };
            summary.suites += 1;
            summary.passed += result.passed;
            summary.failed += result.failed;
            summary.ignored += result.ignored;
            summary.filtered += result.filtered;
            if let Some(name) = target.take().filter(|name| name.starts_with("tests/"))
                && result.passed + result.failed == 0
            {
                violations.push(format!("integration test target {name} ran 0 tests"));
            }
        }
    }
    if summary.suites == 0 {
        violations.push("the log has no `test result:` line".to_owned());
    } else if summary.passed + summary.failed == 0 {
        violations.push("0 tests ran".to_owned());
    }
    if summary.ignored > 0 {
        violations.push(format!("{} test(s) were ignored", summary.ignored));
    }
    if summary.filtered > 0 {
        violations.push(format!("{} test(s) were filtered out", summary.filtered));
    }
    if summary.failed > 0 {
        violations.push(format!("{} test(s) failed", summary.failed));
    }
    if violations.is_empty() {
        Ok(summary)
    } else {
        Err(violations)
    }
}

// `ok. 3 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s`
fn parse_counts(counts: &str) -> Option<Summary> {
    let (_, fields) = counts.split_once(". ")?;
    let mut fields = fields.split(';').map(str::trim);
    let mut count = |suffix| fields.next()?.strip_suffix(suffix)?.parse::<u64>().ok();
    let passed = count(" passed")?;
    let failed = count(" failed")?;
    let ignored = count(" ignored")?;
    count(" measured")?;
    let filtered = count(" filtered out")?;
    Some(Summary {
        passed,
        failed,
        ignored,
        filtered,
        suites: 1,
    })
}

// CARGO_TERM_COLOR=always wraps the `Running` status in SGR escape sequences.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for end in chars.by_ref() {
                if end.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNIT: &str = "     Running unittests src/lib.rs (target/debug/deps/core-1)\n\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";

    fn integration(name: &str, passed: u32, ignored: u32) -> String {
        format!(
            "\u{1b}[1m\u{1b}[92m     Running\u{1b}[0m tests/{name}.rs (target/debug/deps/{name}-2)\n\
             test result: ok. {passed} passed; 0 failed; {ignored} ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
        )
    }

    #[test]
    fn a_green_log_with_empty_unit_targets_passes() {
        let log = format!("{UNIT}{}", integration("money", 3, 0));
        let summary = check_report(&log).unwrap();
        assert_eq!((summary.passed, summary.suites), (3, 2));
    }

    #[test]
    fn filtered_and_incomplete_summaries_fail_the_check() {
        let log = integration("money", 3, 0);
        let filtered = log.replace("0 filtered out", "1 filtered out");
        assert_eq!(
            check_report(&filtered).unwrap_err(),
            ["1 test(s) were filtered out"]
        );
        assert!(check_report(&log.replace("0 ignored; ", "")).is_err());
    }

    #[test]
    fn ignored_tests_fail_the_check() {
        let errors = check_report(&integration("money", 3, 1)).unwrap_err();
        assert_eq!(errors, ["1 test(s) were ignored"]);
    }

    #[test]
    fn an_integration_target_that_ran_nothing_is_reported_by_name() {
        let log = format!(
            "{}{}",
            integration("money", 3, 0),
            integration("remote", 0, 0)
        );
        let errors = check_report(&log).unwrap_err();
        assert_eq!(
            errors,
            ["integration test target tests/remote.rs ran 0 tests"]
        );
    }

    #[test]
    fn a_log_without_summaries_or_tests_fails() {
        assert_eq!(
            check_report("error: could not compile").unwrap_err(),
            ["the log has no `test result:` line"]
        );
        assert_eq!(check_report(UNIT).unwrap_err(), ["0 tests ran"]);
    }

    #[test]
    fn failures_and_doc_tests_are_counted() {
        let log = "   Doc-tests billium_core\ntest result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s\n";
        assert_eq!(check_report(log).unwrap_err(), ["2 test(s) failed"]);
    }
}
