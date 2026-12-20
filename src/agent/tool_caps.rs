//! Tool-output budget knobs — the tuning seam for the tool-output diet
//! (`tool_output_cap` in [`crate::agent::build`]).

/// Apply the family-wide `PHI_MAX_TOOL_OUTPUT_CHARS` override to the computed
/// default. The shipped default (the caller's value) is unchanged when the env
/// is unset; experiments resize the tool-output diet without a rebuild
/// (the phi-agent builder honors the same name).
pub fn env_override(default: usize) -> usize {
    match std::env::var("PHI_MAX_TOOL_OUTPUT_CHARS") {
        Ok(v) => match v.trim().parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => {
                tracing::warn!(
                    value = %v,
                    default,
                    "PHI_MAX_TOOL_OUTPUT_CHARS not a positive integer; keeping default"
                );
                default
            }
        },
        Err(_) => default,
    }
}
