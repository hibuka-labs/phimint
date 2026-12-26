//! Guards for the two-style prompt system (`agent.prompt_style`): the two
//! files are distinct, both carry the product contract, and the resolver
//! maps model names / config overrides to the right style.

use super::super::prompt::*;
use super::super::*;

fn norm(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn two_styles_exist_and_are_distinct() {
    let texts: Vec<String> = PromptStyle::ALL
        .iter()
        .map(|s| system_prompt(*s).to_string())
        .collect();
    for (style, text) in PromptStyle::ALL.iter().zip(&texts) {
        assert!(!text.is_empty(), "{} prompt is empty", style.name());
        assert!(
            text.starts_with("You are phimint"),
            "{} prompt must open with the product identity",
            style.name()
        );
        assert!(
            !text.contains("## Available Skills"),
            "{} prompt must not carry the framework's heading",
            style.name()
        );
        assert!(
            !text.contains("or hand off mid-task"),
            "{} prompt must not waive the rotation handoff",
            style.name()
        );
    }
    for i in 0..texts.len() {
        for j in (i + 1)..texts.len() {
            assert_ne!(
                texts[i],
                texts[j],
                "{} and {} prompts must differ",
                PromptStyle::ALL[i].name(),
                PromptStyle::ALL[j].name()
            );
        }
    }
}

#[test]
fn both_styles_carry_the_shared_product_contract() {
    // The two shipped styles share the product-contract core: the identity,
    // the pronoun rule, the location format and the reply-language pin.
    for style in PromptStyle::ALL {
        let p = norm(system_prompt(style));
        for needle in [
            "general-purpose AI agent",
            "they/them",
            "path:line",
            "Match the user's language",
        ] {
            assert!(
                p.contains(needle),
                "{} prompt is missing the shared contract clause: {needle}",
                style.name()
            );
        }
    }
}

#[test]
fn style_flavors_are_wired() {
    // The principle style stays principle-driven ("enough information to
    // act"); the balanced (general_v1) style carries the explicit
    // fix-the-cause discipline — neither leaks into the other.
    let principle = system_prompt(PromptStyle::Principle);
    assert!(principle.contains("When you have enough information to act, act."));
    assert!(principle.contains("premises, not hypotheses"));
    assert!(!principle.contains("Fix the cause, not just the symptom"));
    let balanced = system_prompt(PromptStyle::Balanced);
    assert!(balanced.contains("Fix the cause, not just the symptom"));
    assert!(!balanced.contains("When you have enough information to act, act."));
}

#[test]
fn the_prompts_present_as_general_agents_not_coding_agents() {
    for style in PromptStyle::ALL {
        let p = system_prompt(style);
        assert!(
            p.starts_with("You are phimint, a general-purpose AI agent"),
            "{} must present itself as a general-purpose AI agent: {}",
            style.name(),
            &p[..60.min(p.len())]
        );
        assert!(
            !p.to_ascii_lowercase().contains("coding agent"),
            "{} must not present itself as a coding agent",
            style.name()
        );
    }
}

#[test]
fn the_styles_pin_reply_language_to_the_users() {
    // The per-call reply-language anchor is gone (2026-12-25): one static
    // line owns the rule now. Without it the English system prompt and tool
    // surface pull long sessions into English against a non-English user.
    for style in PromptStyle::ALL {
        assert!(
            system_prompt(style).contains("Match the user's language"),
            "{} must pin the reply language to the user's own language",
            style.name()
        );
    }
}

#[test]
fn auto_resolves_claude_to_principle_and_everything_else_to_balanced() {
    for flash in [
        "alit-deepseek-v4.1-flash-1214",
        "MiniMax-M3.1-Flash",
        "mimo-v2.6-flash",
        "qwen3.8-FLASH",
    ] {
        assert_eq!(
            resolve_prompt_style(None, flash),
            PromptStyle::Balanced,
            "{flash}"
        );
    }
    for strong in ["claude-opus-5-5", "claude-sonnet-5-5", "CLAUDE-HAIKU-5-5"] {
        assert_eq!(
            resolve_prompt_style(None, strong),
            PromptStyle::Principle,
            "{strong}"
        );
    }
    for mid in ["mimo-v2.6-pro", "gpt-5", "deepseek-v4"] {
        assert_eq!(
            resolve_prompt_style(None, mid),
            PromptStyle::Balanced,
            "{mid}"
        );
    }
}

#[test]
fn mode_parses_from_cli_and_env_spellings() {
    for (raw, want) in [
        ("auto", PromptStyleMode::Auto),
        ("principle", PromptStyleMode::Principle),
        ("balanced", PromptStyleMode::Balanced),
        (" Balanced ", PromptStyleMode::Balanced),
    ] {
        assert_eq!(
            raw.parse::<PromptStyleMode>().unwrap(),
            want,
            "parse {raw:?}"
        );
    }
    let err = "fast".parse::<PromptStyleMode>().unwrap_err();
    assert!(err.contains("auto|principle|balanced"), "{err}");
    let gone = "scaffold".parse::<PromptStyleMode>().unwrap_err();
    assert!(
        gone.contains("auto|principle|balanced"),
        "the withdrawn scaffold spelling must name the surviving set: {gone}"
    );
}

#[test]
fn explicit_mode_pins_every_model() {
    let config = PromptStyleConfig {
        mode: PromptStyleMode::Balanced,
        ..Default::default()
    };
    assert_eq!(
        config.resolve("claude-opus-5-5"),
        PromptStyle::Balanced,
        "explicit mode beats the principle pattern"
    );
    let config = PromptStyleConfig {
        mode: PromptStyleMode::Principle,
        ..Default::default()
    };
    assert_eq!(config.resolve("MiniMax-M3.1-Flash"), PromptStyle::Principle);
}

#[test]
fn overrides_beat_patterns_and_are_case_insensitive() {
    let config = PromptStyleConfig {
        mode: PromptStyleMode::Auto,
        overrides: Some(
            [("MiniMax-M3.1-Flash".to_string(), PromptStyle::Principle)]
                .into_iter()
                .collect(),
        ),
        ..Default::default()
    };
    assert_eq!(config.resolve("minimax-m3.1-flash"), PromptStyle::Principle);
    assert_eq!(config.resolve("mimo-v2.6-flash"), PromptStyle::Balanced);
}

#[test]
fn custom_principle_patterns_replace_the_defaults() {
    let config = PromptStyleConfig {
        mode: PromptStyleMode::Auto,
        principle_patterns: Some(vec!["*pro*".to_string()]),
        overrides: None,
    };
    assert_eq!(config.resolve("mimo-v2.6-pro"), PromptStyle::Principle);
    assert_eq!(
        config.resolve("claude-opus-5-5"),
        PromptStyle::Balanced,
        "the default claude-* pattern is replaced, not merged"
    );
    assert_eq!(
        config.resolve("MiniMax-M3.1-Flash"),
        PromptStyle::Balanced,
        "no principle pattern matches → the Balanced fallback"
    );
}

#[test]
fn wildcard_matching_handles_edges() {
    assert!(pattern_matches("*flash*", "MiniMax-M3.1-Flash"));
    assert!(pattern_matches("claude-*", "claude-opus-5-5"));
    assert!(pattern_matches("gpt-5", "GPT-5"));
    assert!(pattern_matches("*", "anything"));
    assert!(pattern_matches("a*b*c", "axxbyycc"));
    assert!(!pattern_matches("claude-*", "claude"));
    assert!(!pattern_matches("*flash*", "mimo-v2.6-pro"));
    assert!(!pattern_matches("abc", "abcd"));
}

#[test]
fn config_json_parses_and_rejects_unknown_keys() {
    let parsed: PromptStyleConfig = json5::from_str(
        r#"{
            mode: "auto",
            principle_patterns: ["claude-*"],
            overrides: { "MiniMax-M3.1-Flash": "principle" },
        }"#,
    )
    .expect("valid prompt_style config parses");
    assert_eq!(parsed.resolve("MiniMax-M3.1-Flash"), PromptStyle::Principle);
    assert_eq!(parsed.resolve("acme-lite-1"), PromptStyle::Balanced);

    let typo =
        json5::from_str::<PromptStyleConfig>(r#"{ mode: "auto", scaffold_pattern: ["*flash*"] }"#);
    assert!(typo.is_err(), "a typo key must fail, not silently ignore");

    // The scaffold tier was withdrawn (2026-12-26): a config still naming
    // its patterns must fail loudly, not be silently ignored.
    let gone =
        json5::from_str::<PromptStyleConfig>(r#"{ mode: "auto", scaffold_patterns: ["*flash*"] }"#);
    assert!(
        gone.is_err(),
        "the withdrawn scaffold_patterns key must fail"
    );

    let bad_style = json5::from_str::<PromptStyleConfig>(r#"{ overrides: { "m": "fast" } }"#);
    assert!(bad_style.is_err(), "an unknown style name must fail");
}

#[test]
fn styled_compose_uses_the_selected_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let resolver =
        crate::shell::skills::SkillResolver::from_dirs(&[tmp.path().join("nonexistent")]);
    let face = crate::agent::faces::FaceProfile::face_default();
    for style in PromptStyle::ALL {
        let prompt = compose_system_prompt_styled(&resolver, &face, style);
        assert!(
            prompt.starts_with(system_prompt(style)),
            "{} composed prompt must start with its base text",
            style.name()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn engine_build_picks_the_style_from_the_main_model() {
    let ws = tempfile::tempdir().unwrap();
    let flash =
        super::support::system_prompts_received_for_model(ws.path(), "MiniMax-M3.1-Flash", None)
            .await;
    assert!(
        flash
            .iter()
            .any(|p| p.contains("Fix the cause, not just the symptom")),
        "flash main model must get the balanced (general_v1) prompt"
    );
    assert!(
        flash
            .iter()
            .all(|p| !p.contains("When you have enough information to act, act.")),
        "flash main model must not get the principle prompt"
    );

    let claude =
        super::support::system_prompts_received_for_model(ws.path(), "claude-opus-5-5", None).await;
    assert!(
        claude
            .iter()
            .any(|p| p.contains("When you have enough information to act, act.")),
        "claude main model must get the principle prompt"
    );

    let overridden = super::support::system_prompts_received_for_model(
        ws.path(),
        "MiniMax-M3.1-Flash",
        Some(PromptStyleConfig {
            mode: PromptStyleMode::Principle,
            ..Default::default()
        }),
    )
    .await;
    assert!(
        overridden
            .iter()
            .any(|p| p.contains("When you have enough information to act, act.")),
        "explicit mode must override the model-based default"
    );
}
