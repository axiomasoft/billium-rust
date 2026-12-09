//! Build, verify and query the public Rust declaration index for this Cargo workspace.
#![forbid(unsafe_code)]

mod adapters;
mod application;
mod domain;
mod ports;

use std::process::ExitCode;

use adapters::CargoWorkspace;
use application::Command;
use ports::Result;

fn run() -> Result<String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let command =
        match args.as_slice() {
            [cmd] if cmd == "build" => Command::Build,
            [cmd] if cmd == "verify-freshness" => Command::VerifyFreshness,
            [cmd, term] if cmd == "locate" => Command::Locate(term),
            [cmd, term] if cmd == "slice" => Command::Slice(term),
            _ => return Err(
                "usage: billium-ctx <build|verify-freshness|locate QUERY|slice CRATE_OR_SYMBOL>"
                    .into(),
            ),
        };
    application::run(&CargoWorkspace::discover()?, command)
}

fn main() -> ExitCode {
    match run() {
        Ok(result) => {
            println!("{result}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("billium-ctx: {error}");
            ExitCode::FAILURE
        }
    }
}
