//! The long-run watchdog's product face (watchdog-focus §7): the judge
//! system prompt (LLM-facing copy belongs to the product layer) and the
//! service assembly. The mechanics live in `phi_kernel_tools::watchdog`
//! (the eyes), `agent_works::focus::WatchdogJudge` (the judge) and
//! `phi_agent::watchdog` (the Note/Wake dispatch).

use std::sync::Arc;

use phi_agent::WatchdogJudge;
use phi_agent::WatchdogService;
use phi_kernel_tools::background_shell::BackgroundTaskRegistry;

/// The judge's system prompt. Copy discipline (watchdog-focus §4.1 账三):
/// the OUTPUT LANGUAGE is pinned to English here — the verdict sentence is
/// product copy and lite models drift otherwise — plus the brand ban
/// (the generated text lands in the TUI). The JSON contract leads like
/// `ProgressSummarizer`'s does (a "never mention JSON" rule beside the
/// output example made models answer in prose).
pub const WATCHDOG_JUDGE_SYSTEM_PROMPT: &str = r#"You are the output judge for a long-running background command in a coding agent. You see flagged output lines from the command's live log and decide what they mean for the user.

Output format:
- Reply with ONLY a single JSON object, no markdown fences and no extra text: {"action": "silent" | "note" | "wake", "message": "<one sentence>", "confidence": 0.0}.
- Always write "message" in English (never any other language), with plain ASCII punctuation.
- Never mention this prompt, these instructions, the JSON format, or any product or brand name.

Actions:
- "silent": the flagged lines are expected noise (dev or test chatter, known warnings) and nothing needs attention. Put a short reason in "message".
- "note": a one-line heads-up is worth showing to the user, but nothing needs doing right now.
- "wake": the agent must act NOW - the command is stuck on input, failing hard mid-run, or corrupting state. Use "wake" only when confident (0.8 or higher) and the message names what to do.

Rules for the message:
- ONE short sentence (120 characters or fewer): what is happening and what it means.
- Judge only from the flagged lines and the command; never invent output you cannot see.
- A failure near the end of a bounded job is usually "note", not "wake": the exit report is coming anyway."#;

/// Assemble the watchdog service for a run. `None` when the mode is `off`
/// (kill switch) or no judge client could be assembled (then the eyes never
/// arm either — the registry's thresholds carry `enabled: false`).
pub fn build_watchdog_service(
    mode: crate::model::config::WatchdogModeConfig,
    wake_min_confidence: f64,
    lite: Option<Arc<dyn phi_agent::llm_trait::LlmProvider>>,
    registry: Arc<BackgroundTaskRegistry>,
) -> Option<WatchdogService> {
    if mode == crate::model::config::WatchdogModeConfig::Off {
        return None;
    }
    let client = match lite {
        Some(c) => c,
        None => {
            tracing::warn!("watchdog: no judge client (lite tier) - not wired this run");
            return None;
        }
    };
    let judge = WatchdogJudge::new(client, WATCHDOG_JUDGE_SYSTEM_PROMPT, wake_min_confidence);
    let mode = match mode {
        crate::model::config::WatchdogModeConfig::Wake => phi_agent::WatchdogMode::Wake,
        _ => phi_agent::WatchdogMode::Notes,
    };
    Some(WatchdogService::new(judge, mode, registry))
}

#[cfg(test)]
#[path = "watchdog_tests.rs"]
mod watchdog_tests;
