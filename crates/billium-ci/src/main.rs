//! Billium workspace policy checker. Run `billium-ci lint [--path PATH]` or
//! `billium-ci zero-skip --cargo-report LOG`.
#![forbid(unsafe_code)]

mod adapters {
    pub(super) mod php;
}
mod domain;

use std::error::Error;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufRead};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::ExitCode;

use walkdir::WalkDir;

fn lint_file(path: &Path) -> Result<(), Box<dyn Error>> {
    let name = path.file_name().and_then(OsStr::to_str).unwrap_or("");
    let extension = path.extension().and_then(OsStr::to_str).unwrap_or("");
    let manifest = matches!(name, "Cargo.toml" | "Cargo.lock");
    if !manifest && !matches!(extension, "rs" | "php" | "sql") {
        return Ok(());
    }

    let result = (|| {
        domain::check_name(name)?;
        let source = fs::read_to_string(path).map_err(|e| e.to_string())?;
        if manifest {
            domain::manifest::lint_manifest(&source, name == "Cargo.lock")
        } else if extension == "rs" {
            domain::rust::lint_rust(&source)
        } else {
            if extension == "php" {
                adapters::php::check_numbers(path)?;
            }
            domain::lint_storage_or_bridge(&source, extension)
        }
    })();
    result.map_err(|e| format!("{}: {e}", path.display()).into())
}

fn lint_path(root: &Path) -> Result<(), Box<dyn Error>> {
    let entries = WalkDir::new(root).into_iter().filter_entry(|e| {
        !matches!(
            e.file_name().to_str(),
            Some(".git" | "target" | "vendor" | "node_modules")
        )
    });
    for entry in entries {
        let entry = entry?;
        if entry.file_type().is_file() {
            lint_file(entry.path())?;
        }
    }
    Ok(())
}

const USAGE: &str =
    "usage: billium-ci lint [--path PATH | --stdin0] | billium-ci zero-skip --cargo-report LOG";

fn zero_skip(log: &Path) -> Result<(), Box<dyn Error>> {
    let report = fs::read_to_string(log).map_err(|e| format!("{}: {e}", log.display()))?;
    match domain::zero_skip::check_report(&report) {
        Ok(summary) => {
            println!(
                "billium-ci zero-skip: {} passed in {} suites, 0 ignored",
                summary.passed, summary.suites
            );
            Ok(())
        }
        Err(violations) => Err(format!("{}: {}", log.display(), violations.join("; ")).into()),
    }
}

fn run_cli() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [lint] if lint == "lint" => lint_path(Path::new("."))?,
        [lint, flag, path] if lint == "lint" && flag == "--path" => lint_path(Path::new(path))?,
        [lint, flag] if lint == "lint" && flag == "--stdin0" => {
            for path in io::stdin().lock().split(0) {
                lint_file(Path::new(OsStr::from_bytes(&path?)))?;
            }
        }
        [command, flag, log] if command == "zero-skip" && flag == "--cargo-report" => {
            return zero_skip(Path::new(log));
        }
        _ => return Err(USAGE.into()),
    }
    println!("billium-ci lint: 0 violations");
    Ok(())
}

fn main() -> ExitCode {
    match run_cli() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("billium-ci: {error}");
            ExitCode::FAILURE
        }
    }
}
