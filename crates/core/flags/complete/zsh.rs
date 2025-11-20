/*!
Provides completions for ripgrep's CLI for the zsh shell.

Unlike completion short for other shells (at time of writing), zsh's
completions for ripgrep are maintained by hand. This is because:

1. They are lovingly written by an expert in such things.
2. Are much higher in quality than the ones below that are auto-generated.
Namely, the zsh completions take application level context about flag
compatibility into account.
3. There is a CI script that fails if a new flag is added to ripgrep that
isn't included in the zsh completions.
4. There is a wealth of documentation in the zsh script explaining how it
works and how it can be extended.

In principle, I'd be open to maintaining any completion script by hand so
long as it meets criteria 3 and 4 above.
*/

/// Escapes a string for safe use within zsh double-quoted strings.
/// 
/// This function escapes characters that have special meaning in zsh double-quoted
/// strings to prevent shell injection and parsing errors:
/// - Double quotes (") → \"
/// - Backslashes (\) → \\
/// - Dollar signs ($) → \$ (prevents variable expansion)
/// - Backticks (`) → \` (prevents command substitution)
fn escape_zsh_literal(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '"' => r#"\""#.to_string(),
            '\\' => r"\\".to_string(),
            '$' => r"\$".to_string(),
            '`' => r"\`".to_string(),
            _ => c.to_string(),
        })
        .collect()
}

/// Generate completions for zsh.
pub(crate) fn generate() -> String {
    let hyperlink_alias_descriptions = grep::printer::hyperlink_aliases()
        .iter()
        .map(|alias| {
            format!(
                r#"    {}:"{}""#,
                escape_zsh_literal(alias.name()),
                escape_zsh_literal(alias.description())
            )
        })
        .collect::<Vec<String>>()
        .join("\n");
    include_str!("rg.zsh")
        .replace("!ENCODINGS!", super::ENCODINGS.trim_end())
        .replace("!HYPERLINK_ALIASES!", &hyperlink_alias_descriptions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_escape_zsh_literal_basic() {
        assert_eq!(escape_zsh_literal("simple"), "simple");
        assert_eq!(escape_zsh_literal(""), "");
    }

    #[test]
    fn test_escape_zsh_literal_quotes() {
        assert_eq!(escape_zsh_literal(r#"has "quotes""#), r#"has \"quotes\""#);
        assert_eq!(escape_zsh_literal(r#""start and end""#), r#"\"start and end\""#);
    }

    #[test]
    fn test_escape_zsh_literal_backslashes() {
        assert_eq!(escape_zsh_literal(r"has\backslash"), r"has\\backslash");
        assert_eq!(escape_zsh_literal(r"\start"), r"\\start");
        assert_eq!(escape_zsh_literal(r"end\"), r"end\\");
    }

    #[test]
    fn test_escape_zsh_literal_dollar_signs() {
        assert_eq!(escape_zsh_literal("has$variable"), r"has\$variable");
        assert_eq!(escape_zsh_literal("$start"), r"\$start");
        assert_eq!(escape_zsh_literal("end$"), r"end\$");
    }

    #[test]
    fn test_escape_zsh_literal_backticks() {
        assert_eq!(escape_zsh_literal("has`command`"), r"has\`command\`");
        assert_eq!(escape_zsh_literal("`start"), r"\`start");
        assert_eq!(escape_zsh_literal("end`"), r"end\`");
    }

    #[test]
    fn test_escape_zsh_literal_combined() {
        assert_eq!(
            escape_zsh_literal(r#"complex "string" with\backslash $var and `cmd`"#),
            r#"complex \"string\" with\\backslash \$var and \`cmd\`"#
        );
    }

    #[test]
    fn test_escape_zsh_literal_current_aliases() {
        // Test that current alias descriptions don't contain problematic characters
        // This test will fail if any alias description contains unescaped quotes
        for alias in grep::printer::hyperlink_aliases() {
            let name = alias.name();
            let description = alias.description();
            
            // Verify that names and descriptions don't contain problematic characters
            // that would break zsh completion without escaping
            assert!(!name.contains('"'), "Alias name '{}' contains unescaped quotes", name);
            assert!(!name.contains('\\'), "Alias name '{}' contains unescaped backslashes", name);
            assert!(!name.contains('$'), "Alias name '{}' contains unescaped dollar signs", name);
            assert!(!name.contains('`'), "Alias name '{}' contains unescaped backticks", name);
            
            assert!(!description.contains('"'), "Alias description '{}' contains unescaped quotes", description);
            assert!(!description.contains('\\'), "Alias description '{}' contains unescaped backslashes", description);
            assert!(!description.contains('$'), "Alias description '{}' contains unescaped dollar signs", description);
            assert!(!description.contains('`'), "Alias description '{}' contains unescaped backticks", description);
        }
    }

    #[test]
    fn test_generate_produces_valid_output() {
        // Test that the generate function produces output without panicking
        let output = generate();
        assert!(!output.is_empty());
        
        // Verify that the output contains escaped hyperlink aliases
        assert!(output.contains("!HYPERLINK_ALIASES!") == false, "Template placeholder should be replaced");
    }
}
