use toml_edit::{DocumentMut, Item, TableLike};

use super::{banned_crate, check_name};

fn check_dependency(name: &str) -> Result<(), String> {
    if banned_crate(name) {
        return Err(format!("[L09] banned dependency `{name}`"));
    }
    Ok(())
}

fn check_dependencies(table: &dyn TableLike) -> Result<(), String> {
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(dependencies) = table.get(key).and_then(Item::as_table_like) {
            for (alias, spec) in dependencies.iter() {
                let package = spec.get("package").and_then(Item::as_str).unwrap_or(alias);
                check_dependency(package)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn lint_manifest(source: &str, lock: bool) -> Result<(), String> {
    let doc = source.parse::<DocumentMut>().map_err(|e| e.to_string())?;
    if lock {
        for package in doc
            .get("package")
            .and_then(Item::as_array_of_tables)
            .into_iter()
            .flatten()
        {
            if let Some(name) = package.get("name").and_then(Item::as_str) {
                check_dependency(name)?;
            }
        }
    } else {
        for key in ["package", "lib"] {
            if let Some(name) = doc
                .get(key)
                .and_then(|t| t.get("name"))
                .and_then(Item::as_str)
            {
                check_name(name)?;
            }
        }
        for bin in doc
            .get("bin")
            .and_then(Item::as_array_of_tables)
            .into_iter()
            .flatten()
        {
            if let Some(name) = bin.get("name").and_then(Item::as_str) {
                check_name(name)?;
            }
        }
        check_dependencies(doc.as_table())?;
        if let Some(workspace) = doc.get("workspace").and_then(Item::as_table_like) {
            check_dependencies(workspace)?;
        }
        if let Some(targets) = doc.get("target").and_then(Item::as_table_like) {
            for (_, target) in targets.iter() {
                if let Some(table) = target.as_table_like() {
                    check_dependencies(table)?;
                }
            }
        }
    }
    Ok(())
}
