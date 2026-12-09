use serde_json::{Value, json};

use crate::domain::AstFacts;
use crate::ports::Result;

// Reserve the CLI's trailing newline inside the donor's progressive output budgets.
fn bounded(mut response: Value, field: &str, rows: Vec<Value>, limit: usize) -> Result<String> {
    response[field] = json!([]);
    let mut used = serde_json_canonicalizer::to_vec(&response)?.len() + 1;
    if used > limit {
        return Err("query metadata exceeds the output budget".into());
    }
    let mut kept = Vec::new();
    for row in rows {
        used += serde_json_canonicalizer::to_vec(&row)?.len() + usize::from(!kept.is_empty());
        if used > limit {
            break;
        }
        kept.push(row);
    }
    response[field] = Value::Array(kept);
    Ok(serde_json_canonicalizer::to_string(&response)?)
}

pub(super) fn locate(facts: &AstFacts, term: &str) -> Result<String> {
    let query = term.trim().to_ascii_lowercase();
    if query.is_empty() {
        return Err("locate requires a non-empty query".into());
    }
    let mut matches = Vec::new();
    for krate in &facts.crates {
        if krate.name.to_ascii_lowercase().contains(&query) {
            matches.push(json!({"kind":"crate", "name":krate.name, "path":krate.relative_path}));
        }
        for symbol in &krate.public_symbols {
            if symbol.name.to_ascii_lowercase().contains(&query)
                || symbol.signature.to_ascii_lowercase().contains(&query)
            {
                matches.push(json!({
                    "kind":symbol.kind, "crate":krate.name, "name":symbol.name,
                    "file":symbol.file, "line":symbol.line,
                }));
            }
        }
    }
    matches.sort_by_key(|row| {
        !row["name"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(&query))
    });
    bounded(
        json!({"query":term,"total":matches.len()}),
        "matches",
        matches,
        2560,
    )
}

pub(super) fn slice(facts: &AstFacts, term: &str) -> Result<String> {
    let by_name = facts
        .crates
        .iter()
        .find(|c| c.name == term || c.name.strip_prefix("billium-") == Some(term));
    let krate = match by_name {
        Some(krate) => krate,
        None => {
            let mut owners = facts
                .crates
                .iter()
                .filter(|c| c.public_symbols.iter().any(|s| s.name == term));
            let owner = owners
                .next()
                .ok_or_else(|| format!("unknown crate or symbol: {term}"))?;
            if owners.next().is_some() {
                return Err(format!("ambiguous symbol {term}; slice its crate by name").into());
            }
            owner
        }
    };
    let mut symbols: Vec<_> = krate.public_symbols.iter().collect();
    symbols.sort_by_key(|s| {
        let priority = match s.kind.as_str() {
            "trait" => 0,
            "struct" => 1,
            "enum" => 2,
            "mod" => 3,
            _ => 4,
        };
        (s.name != term, priority, &s.file, s.line)
    });
    let response = json!({
        "crate":krate.name, "path":krate.relative_path, "dependencies":krate.dependencies,
        "dependents":krate.dependents, "totalSymbols":symbols.len(),
    });
    let rows = symbols
        .into_iter()
        .map(serde_json::to_value)
        .collect::<serde_json::Result<_>>()?;
    bounded(response, "symbols", rows, 12288)
}
