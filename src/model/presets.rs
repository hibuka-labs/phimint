//! The `/model` picker's endpoint-preset rows: the family's preset catalog
//! (`llm_unified::endpoint_presets` — the "name → endpoint" half-table)
//! adapted to the product's config vocabulary.
//!
//! This layer owns the product spellings the catalog deliberately does not:
//! the answer key (`preset:{id}`, collision-proof against model names), the
//! `${ENV:VAR}` reference form the config file may safely hold, the picker
//! labels/notes, and the setup note on the confirm line. All of it is derived
//! from ROW DATA — adding a provider to the catalog adds one row and no code
//! here changes. Experimental rows say so ("not live-tested"), never
//! "supported".

use llm_unified::endpoint_presets::{self, EndpointPreset};

use crate::model::picker_rows::Candidate;

/// The picker answer key of a preset row. The `preset:` prefix keeps it out
/// of the model-name namespace entirely: a typed `/model preset:deepseek`
/// resolves to the row, and no real model name can shadow it.
pub fn answer_key(preset: &EndpointPreset) -> String {
    format!("preset:{}", preset.id)
}

/// The catalog as picker candidates. Presentation order is this layer's
/// call: the stable rows first (the onboarding value), the experimental ones
/// pinned last with their marking — the catalog's own order is data.
pub fn preset_candidates() -> Vec<Candidate> {
    let mut presets: Vec<&'static EndpointPreset> = endpoint_presets::PRESETS.iter().collect();
    presets.sort_by_key(|p| p.experimental);
    presets
        .into_iter()
        .map(|preset| Candidate {
            answer_key: answer_key(preset),
            model: preset.model.to_string(),
            base_url: preset.resolved_base_url(),
            // The REFERENCE, not the resolved secret — persistence writes
            // this back to the config file (the dotfiles promise), and the
            // provider build is where it resolves.
            api_key: format!("${{ENV:{}}}", preset.api_key_env),
            protocol: preset.protocol.to_string(),
            tiers: Vec::new(),
            current: false,
            from_full: false,
            label: Some(format!("{} — {}", preset.name, preset.model)),
            note: Some(if preset.experimental {
                "preset · experimental (not live-tested)".to_string()
            } else {
                "preset".to_string()
            }),
        })
        .collect()
}

/// The setup note a preset pick appends to the confirm line — composed from
/// the row data (no per-provider copy, so the catalog stays one-row
/// extensible): the row's name with its experimental marking, the api-key
/// line ([`key_line`] — the reference, and the command to set it when it is
/// missing), and any `{slot}` the base_url still carries. `None` for
/// non-preset answers.
pub fn setup_note(answer_key: &str) -> Option<String> {
    let preset = endpoint_presets::by_id(answer_key.strip_prefix("preset:")?)?;
    let mut out = format!(
        "\n  preset: {}{}",
        preset.name,
        if preset.experimental {
            " (experimental support — not live-tested yet)"
        } else {
            ""
        }
    );
    out.push_str(&format!(
        "\n{}",
        key_line(
            preset.api_key_env,
            std::env::var(preset.api_key_env).is_ok()
        )
    ));
    if let Some(slot) = first_slot(&preset.resolved_base_url()) {
        out.push_str(&format!(
            "\n  fill in the {{{slot}}} placeholder in config.json"
        ));
    }
    Some(out)
}

/// The setup note's api-key line: the reference, and — while the variable is
/// missing — the exact command to run and the restart it takes (a process's
/// environment is fixed at spawn, so a variable set after launch is invisible
/// to this run). Pure in the set/unset axis so both spellings are testable
/// without touching the process env.
fn key_line(name: &str, set: bool) -> String {
    if set {
        return format!("  api key: ${{ENV:{name}}} — already set");
    }
    format!(
        "  api key: ${{ENV:{name}}} — not set; run `{}` and restart phimint",
        crate::model::config::set_command(name)
    )
}

/// The first unfilled `{slot}` of a base_url template, if any.
fn first_slot(base_url: &str) -> Option<&str> {
    let start = base_url.find('{')? + 1;
    let end = base_url[start..].find('}')? + start;
    Some(&base_url[start..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// protects: every catalog row becomes a candidate that installs exactly
    /// what the row says — the model name, the resolved base_url (the
    /// deployment slot filled), the `${ENV:VAR}` reference (never a secret),
    /// and a collision-proof answer key. fails_when: a row's endpoint drifts
    /// in adaptation or a key can collide with a model name.
    #[test]
    fn candidates_install_what_the_rows_say() {
        let rows = preset_candidates();
        assert_eq!(rows.len(), endpoint_presets::PRESETS.len());
        for row in &rows {
            assert!(
                row.answer_key.starts_with("preset:"),
                "{:?}",
                row.answer_key
            );
            assert!(!row.model.is_empty());
            assert!(row.base_url.starts_with("https://"));
            assert!(
                row.api_key.starts_with("${ENV:") && row.api_key.ends_with('}'),
                "the key is a reference: {}",
                row.api_key
            );
            assert!(
                !row.api_key.contains("sk-"),
                "no literal secret rides a preset row"
            );
        }
        let azure = rows
            .iter()
            .find(|r| r.answer_key == "preset:azure")
            .unwrap();
        assert!(
            azure.base_url.contains("/openai/deployments/"),
            "the deployment mapping is filled in: {}",
            azure.base_url
        );
    }

    /// protects: presentation puts the stable rows first and pins the
    /// experimental pair last, each marked where it stands — a picker is an
    /// onboarding surface, not a table dump. fails_when: an untested row
    /// leads the list or drops its marking.
    #[test]
    fn stable_rows_lead_and_experimental_rows_are_marked() {
        let rows = preset_candidates();
        let last_two: Vec<&str> = rows
            .iter()
            .skip(rows.len() - 2)
            .map(|r| r.answer_key.as_str())
            .collect();
        assert_eq!(last_two, vec!["preset:gemini", "preset:azure"]);
        for row in &rows[..rows.len() - 2] {
            assert_eq!(row.note.as_deref(), Some("preset"));
        }
        for row in &rows[rows.len() - 2..] {
            assert_eq!(
                row.note.as_deref(),
                Some("preset · experimental (not live-tested)")
            );
        }
    }

    /// protects: the setup note is derived from row data — the experimental
    /// marking, the api-key line (the reference always; the command when the
    /// variable is missing), and a left-open `{resource}` slot — and says
    /// nothing for a non-preset pick. fails_when: the note hardcodes provider
    /// copy, hides an unset key, or fires for a plain model name.
    #[test]
    fn the_setup_note_is_derived_from_row_data() {
        let note = setup_note("preset:azure").expect("note");
        assert!(note.contains("experimental"), "{note}");
        assert!(note.contains("${ENV:AZURE_OPENAI_API_KEY}"), "{note}");
        assert!(note.contains("{resource}"), "the slot is named: {note}");
        let gemini = setup_note("preset:gemini").expect("note");
        assert!(gemini.contains("${ENV:GEMINI_API_KEY}"), "{gemini}");
        assert!(setup_note("deepseek-chat").is_none(), "not a preset id");
        assert!(setup_note("preset:nonexistent").is_none(), "unknown row");
    }

    /// protects: the api-key line teaches the HOW, not just the name — the
    /// unset spelling carries the exact command and the restart it takes,
    /// the set spelling stays quiet. fails_when: the command is missing from
    /// the unset line or shown when there is nothing to set.
    #[test]
    fn the_key_line_shows_the_command_only_while_it_is_missing() {
        let unset = key_line("DEEPSEEK_API_KEY", false);
        assert!(unset.contains("${ENV:DEEPSEEK_API_KEY}"), "{unset}");
        assert!(
            unset.contains(&crate::model::config::set_command("DEEPSEEK_API_KEY")),
            "the command is quoted verbatim: {unset}"
        );
        assert!(unset.contains("restart"), "{unset}");
        let set = key_line("DEEPSEEK_API_KEY", true);
        assert!(set.contains("already set"), "{set}");
        assert!(
            !set.contains("export") && !set.contains("setx"),
            "no command when there is nothing to set: {set}"
        );
    }

    /// protects: the command is the platform's real spelling — the thing a
    /// user can paste — not a placeholder that merely satisfies the note's
    /// contains-check. fails_when: `set_command` drifts into a spelling the
    /// shell would not accept.
    #[test]
    fn the_set_command_is_the_platform_spelling() {
        let cmd = crate::model::config::set_command("SOME_KEY");
        assert!(cmd.contains("SOME_KEY"), "{cmd}");
        if cfg!(windows) {
            assert!(cmd.starts_with("setx SOME_KEY"), "{cmd}");
        } else {
            assert!(cmd.starts_with("export SOME_KEY="), "{cmd}");
        }
    }
}
