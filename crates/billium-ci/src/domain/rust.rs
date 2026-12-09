use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::Lit;

use super::{banned_crate, check_gl, check_name};

pub(crate) fn lint_rust(source: &str) -> Result<(), String> {
    let tokens = source.parse::<TokenStream>().map_err(|e| e.to_string())?;
    check_tokens(tokens, false)
}

// Token trees also cover SQLx imports and wire fields inside macro arguments.
fn check_tokens(tokens: TokenStream, sqlx_group: bool) -> Result<(), String> {
    let mut sqlx_path = false;
    for token in tokens {
        let line = token.span().start().line;
        let result = match token {
            TokenTree::Group(group) => {
                let import = group.delimiter() == Delimiter::Brace && (sqlx_path || sqlx_group);
                sqlx_path = false;
                check_tokens(group.stream(), import)?;
                continue;
            }
            TokenTree::Ident(ident) => {
                let text = ident.to_string();
                let name = text.strip_prefix("r#").unwrap_or(&text);
                let in_sqlx = sqlx_path || sqlx_group;
                sqlx_path = name == "sqlx" || (in_sqlx && name == "any");
                if matches!(name, "f32" | "f64") {
                    Err(format!("[L01] floating-point type `{name}`"))
                } else if in_sqlx && name.starts_with("Any") {
                    Err(format!("sqlx::{name} requires an explicit PostgreSQL type"))
                } else if banned_crate(name) {
                    Err(format!("[L09] banned crate `{name}`"))
                } else {
                    check_name(name).and_then(|()| check_gl(name))
                }
            }
            TokenTree::Punct(p) => {
                if p.as_char() != ':' {
                    sqlx_path = false;
                }
                Ok(())
            }
            TokenTree::Literal(literal) => {
                sqlx_path = false;
                match syn::parse2::<Lit>(TokenTree::Literal(literal).into()) {
                    Ok(Lit::Float(_)) => Err("[L01] floating-point literal".to_owned()),
                    Ok(Lit::Int(n)) if matches!(n.suffix(), "f32" | "f64") => {
                        Err("[L01] floating-point literal".to_owned())
                    }
                    Ok(Lit::Str(s)) => check_gl(&s.value()),
                    Err(error) => Err(error.to_string()),
                    _ => Ok(()),
                }
            }
        };
        result.map_err(|e| format!("line {line}: {e}"))?;
    }
    Ok(())
}
