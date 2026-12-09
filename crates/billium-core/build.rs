//! Embed the pinned contract's ISO codes and scales for allocation-free lookups.
use serde::Deserialize;
use std::{env, error::Error, fs, path::PathBuf};

#[derive(Deserialize)]
struct Catalog {
    currencies: Vec<Currency>,
}

#[derive(Deserialize)]
struct Currency {
    code: String,
    scale: u8,
}

fn main() -> Result<(), Box<dyn Error>> {
    let path = "../../contracts/reference/billium/specs/versions/0.3.0/currencies.json";
    println!("cargo:rerun-if-changed={path}");
    let catalog: Catalog = serde_json::from_slice(&fs::read(path)?)?;
    let mut currencies: Vec<_> = catalog
        .currencies
        .into_iter()
        .map(|c| (c.code, c.scale))
        .collect();
    currencies.sort_by(|a, b| a.0.cmp(&b.0));
    let out = PathBuf::from(env::var("OUT_DIR")?);
    fs::write(out.join("currencies.rs"), format!("&{currencies:?}"))?;
    Ok(())
}
