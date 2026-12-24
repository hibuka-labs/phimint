//! Tool-output budget knobs — the tuning seam for the tool-output diet
//! (`tool_output_cap` in `crate::agent::build`).

/// Apply the family-wide `PHI_MAX_TOOL_OUTPUT_CHARS` override to the computed
/// default. The shipped default (the caller's value) is unchanged when the env
/// is unset; experiments resize the tool-output diet without a rebuild
/// (the phi-agent builder honors the same name).
pub fn env_override(default: usize) -> usize {
    match std::env::var("PHI_MAX_TOOL_OUTPUT_CHARS") {
        Ok(v) => parse_cap(&v, default),
        Err(_) => default,
    }
}

/// Parse the override value. Split out from [`env_override`] so the parsing
/// rules (positive integer only; anything else keeps the default) are
/// testable without mutating the process environment.
fn parse_cap(raw: &str, default: usize) -> usize {
    match raw.trim().parse::<usize>() {
        Ok(n) if n > 0 => n,
        _ => {
            tracing::warn!(
                value = %raw,
                default,
                "PHI_MAX_TOOL_OUTPUT_CHARS not a positive integer; keeping default"
            );
            default
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_positive_integer_wins_over_the_default() {
        assert_eq!(parse_cap("4096", 131_072), 4096);
    }

    #[test]
    fn surrounding_whitespace_is_ignored() {
        assert_eq!(parse_cap("  4096\t", 131_072), 4096);
    }

    #[test]
    fn zero_keeps_the_default() {
        assert_eq!(parse_cap("0", 131_072), 131_072);
    }

    #[test]
    fn a_negative_value_keeps_the_default() {
        assert_eq!(parse_cap("-1", 131_072), 131_072);
    }

    #[test]
    fn a_non_numeric_value_keeps_the_default() {
        assert_eq!(parse_cap("many", 131_072), 131_072);
    }

    #[test]
    fn an_empty_value_keeps_the_default() {
        assert_eq!(parse_cap("", 131_072), 131_072);
    }

    #[test]
    fn a_value_too_large_for_usize_keeps_the_default() {
        assert_eq!(parse_cap("99999999999999999999999999", 131_072), 131_072);
    }
}
