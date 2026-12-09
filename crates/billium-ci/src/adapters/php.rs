use std::{fs::File, path::Path, process::Command};

// PHP's lexer distinguishes money-like strings from numeric literals, including exponent notation.
pub(crate) fn check_numbers(path: &Path) -> Result<(), String> {
    let output = Command::new("php")
        .args(["-r", r#"
            foreach (token_get_all(stream_get_contents(STDIN)) as $token) {
                if (!is_array($token)) continue;
                [$id, $text, $line] = $token;
                if ($id === T_DNUMBER || $id === T_DOUBLE_CAST ||
                    ($id === T_STRING && in_array(strtolower($text), ['float', 'double', 'floatval', 'doubleval'], true))) {
                    fwrite(STDERR, "line $line: [L01] floating-point token `$text`\n");
                    exit(1);
                }
            }
        "#])
        .stdin(File::open(path).map_err(|e| e.to_string())?)
        .output()
        .map_err(|e| format!("start PHP tokenizer: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(())
}
