use std::collections::BTreeMap;
use std::error::Error;
use std::io::{BufRead, Write};

use billium_core::scan_json_strict;
use serde::{Deserialize, Serialize, de::IgnoredAny};

use crate::money::{Output, Step};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    Start {
        protocol: u8,
    },
    Config {
        profile: String,
    },
    Run {
        id: String,
        #[serde(rename = "given")]
        _given: BTreeMap<String, IgnoredAny>,
        script: Vec<Step>,
    },
    Stop,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Reply {
    Ready {
        adapter: &'static str,
        spec_rev: &'static str,
        ops: &'static [&'static str],
    },
    Ok,
    Result {
        id: String,
        outputs: Vec<Output>,
    },
}

enum State {
    Start,
    Configure,
    Running,
}

pub(crate) fn serve(
    input: impl BufRead,
    mut output: impl Write,
    ops: &'static [&'static str],
) -> Result<(), Box<dyn Error>> {
    let mut state = State::Start;
    for line in input.lines() {
        let request = scan_json_strict(line?.as_bytes())?.decode::<Request>()?;
        let reply = match (&state, request) {
            (State::Start, Request::Start { protocol: 1 }) => {
                state = State::Configure;
                Reply::Ready {
                    adapter: "rust",
                    spec_rev: "2027-01",
                    ops,
                }
            }
            (State::Configure, Request::Config { profile }) if profile == "rust" => {
                state = State::Running;
                Reply::Ok
            }
            (State::Running, Request::Run { id, script, .. })
                if !id.is_empty() && !script.is_empty() =>
            {
                Reply::Result {
                    id,
                    outputs: script.into_iter().map(|step| step.execute(ops)).collect(),
                }
            }
            (_, Request::Stop) => return Ok(()),
            _ => return Err("invalid conformance request or handshake order".into()),
        };
        serde_json_canonicalizer::to_writer(&reply, &mut output)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Err("conformance input closed before stop".into())
}
