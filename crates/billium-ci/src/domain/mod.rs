pub(super) mod manifest;
pub(super) mod rust;
pub(super) mod zero_skip;

pub(super) fn banned_crate(name: &str) -> bool {
    matches!(
        name,
        "serde_jcs" | "chrono" | "sea-orm" | "sea_orm" | "serde_yaml" | "serde_yml"
    )
}

pub(super) fn check_name(name: &str) -> Result<(), String> {
    let lower = name.to_ascii_lowercase().replace('-', "_");
    let phase = ["p", "r", "round", "phase"].iter().any(|prefix| {
        lower
            .strip_prefix(prefix)
            .and_then(|suffix| suffix.split_once('_'))
            .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    if phase || lower.contains("billium_rust") || lower.contains("billiumrust") {
        return Err(format!("use a permanent Billium name for `{name}`"));
    }
    Ok(())
}

fn word_boundary(c: char) -> bool {
    !c.is_alphanumeric() && c != '_'
}

fn gl_token(value: &str) -> Option<&'static str> {
    include_str!("gl-tokens.txt")
        .split_whitespace()
        .find(|token| {
            value.match_indices(token).any(|(start, s)| {
                value[..start].chars().next_back().is_none_or(word_boundary)
                    && value[start + s.len()..]
                        .chars()
                        .next()
                        .is_none_or(word_boundary)
            })
        })
}

fn check_gl(value: &str) -> Result<(), String> {
    if let Some(token) = gl_token(value) {
        return Err(format!("[L03] GL account or wire field `{token}`"));
    }
    Ok(())
}

pub(super) fn lint_storage_or_bridge(source: &str, extension: &str) -> Result<(), String> {
    for (i, line) in source.lines().enumerate() {
        let line = line.trim_start();
        if ["//", "--", "# ", "/*", "*"]
            .iter()
            .any(|p| line.starts_with(p))
        {
            continue;
        }
        check_gl(line).map_err(|e| format!("line {}: {e}", i + 1))?;
        if extension != "sql" {
            continue;
        }
        for word in line.split(word_boundary) {
            let lower = word.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "float" | "double" | "real" | "float4" | "float8"
            ) {
                return Err(format!(
                    "line {}: [L01] floating-point type `{word}`",
                    i + 1
                ));
            }
        }
    }
    Ok(())
}
