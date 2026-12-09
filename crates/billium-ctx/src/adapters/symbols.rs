use quote::ToTokens;
use syn::{Ident, Item, TraitItem, Visibility};

use crate::domain::SymbolFact;
use crate::ports::Result;

pub(super) fn collect(file: &str, source: &str, symbols: &mut Vec<SymbolFact>) -> Result<()> {
    let ast = syn::parse_file(source).map_err(|e| format!("{file}: {e}"))?;
    declarations(file, &ast.items, symbols);
    Ok(())
}

fn declarations(file: &str, items: &[Item], symbols: &mut Vec<SymbolFact>) {
    for item in items {
        // Private modules can own public declarations re-exported by the crate facade.
        if let Item::Mod(module) = item
            && let Some((_, nested)) = &module.content
        {
            declarations(file, nested, symbols);
        }
        let (vis, kind, ident, signature): (&Visibility, &str, &Ident, String) = match item {
            Item::Struct(i) => (
                &i.vis,
                "struct",
                &i.ident,
                format!("pub struct {}", i.ident),
            ),
            Item::Enum(i) => {
                let variants = i
                    .variants
                    .iter()
                    .take(8)
                    .map(|v| v.ident.to_string())
                    .collect::<Vec<_>>();
                (
                    &i.vis,
                    "enum",
                    &i.ident,
                    format!("pub enum {} {{ {} }}", i.ident, variants.join(", ")),
                )
            }
            Item::Trait(i) => {
                let methods = i
                    .items
                    .iter()
                    .filter_map(|m| match m {
                        TraitItem::Fn(f) => Some(f.sig.ident.to_string()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                (
                    &i.vis,
                    "trait",
                    &i.ident,
                    format!("pub trait {} {{ {} }}", i.ident, methods.join(", ")),
                )
            }
            Item::Fn(i) => (
                &i.vis,
                "fn",
                &i.sig.ident,
                format!("pub {}", i.sig.to_token_stream()),
            ),
            Item::Type(i) => (
                &i.vis,
                "type",
                &i.ident,
                format!("pub type {} = {}", i.ident, i.ty.to_token_stream()),
            ),
            Item::Mod(i) => (&i.vis, "mod", &i.ident, format!("pub mod {}", i.ident)),
            Item::Const(i) => (
                &i.vis,
                "const",
                &i.ident,
                format!("pub const {}: {}", i.ident, i.ty.to_token_stream()),
            ),
            _ => continue,
        };
        if matches!(vis, Visibility::Public(_)) {
            symbols.push(SymbolFact {
                kind: kind.into(),
                name: ident.to_string(),
                file: file.into(),
                line: ident.span().start().line,
                signature,
            });
        }
    }
}
