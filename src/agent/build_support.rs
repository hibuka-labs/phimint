//! Assembly helpers for [`super::build()`]: the diagnostics mount, the memory
//! write-path limits, the reasoning-loop guard config and the reasoning-effort
//! mapping. Split out of `build.rs` to respect the 1000-line file rule.
//!
//! The link carries parentheses on purpose: `super::build` names both the
//! module (`agent::build`) and the function inside it (`agent::build::build`),
//! and rustdoc refuses an ambiguous intra-doc link — with `-D warnings` that
//! is a hard error, not a warning.

use super::*;
use phi_agent::AgentBuilder;
use std::path::Path;

/// Register the LSP-backed `diagnostics` tool.
pub(super) fn register_diagnostics(
    builder: AgentBuilder,
    workspace_root: &Path,
    activation: phi_agent::ToolActivation,
    profile: std::sync::Arc<crate::agent::faces::FaceProfile>,
) -> AgentBuilder {
    let lsp_manager = LspManager::new(
        workspace_root.to_path_buf(),
        ClientInfo {
            name: "phimint".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
        },
        |p| {
            code_intel::lang::lsp_spec_for_path(&p.to_string_lossy()).map(|spec| LspServerSpec {
                command: spec.command.iter().map(|s| s.to_string()).collect(),
                pull_diagnostics: spec.pull_diagnostics,
            })
        },
    );
    // The async push leg (tool-adjustment-design §3.7): a non-empty
    // publishDiagnostics mounts what the profile's `lsp_publish` row wires
    // and queues the false-clean rescue entry; the hint band and the
    // turn-end rescue carry it to the model (see `diagnostics_push`).
    lsp_manager.set_publish_hook(crate::agent::trigger::diagnostics_publish_hook(
        profile, activation,
    ));
    builder.register_tool(DiagnosticsTool::new(
        Arc::new(lsp_manager),
        workspace_root.to_path_buf(),
    ))
}

/// phimint's product overrides for the memory write-path limits (design §12:
/// defaults live in `agent-works`' `MemoryLimits`; the product tunes them here).
///
/// This is the product-controlled entry for the memory limits — the one place a
/// `[memory]` config section, CLI flag, or env var feeds. Today it sets
/// phimint's chosen values explicitly (so the numbers are owned by the product,
/// not inherited invisibly from the framework); the config-file plumbing that
/// fills these fields is the deferred product surface.
pub fn apply_product_memory_limits(memory: &mut MemoryConfig) {
    memory.limits.enabled = true;
    memory.limits.hook_max_chars = 80;
    memory.limits.body_max_chars = 3000;
    memory.limits.index_max_bytes = 10_240;
    memory.limits.store_hard_entries = 500;
}

/// The reasoning-loop guard: nudge, then disable thinking, failing open.
pub(super) fn guard_config() -> DefaultGuardConfig {
    DefaultGuardConfig {
        reasoning_only_nudge:
            "STOP THINKING. You have been reasoning too long without taking action. \
            IMMEDIATELY call a tool or provide your final answer. Do NOT produce more reasoning. \
            Just DO something NOW."
                .to_string(),
        // From the second strike on, the generic nudge is too weak — the model
        // keeps reasoning (or goes looking for the answer elsewhere on the
        // machine) and never lands the change. 2026-12-11 (carbon, MiniMax):
        // two rounds of reasoning-only, then three silent ones, then a failed
        // run and an empty patch — after 52 turns of real work.
        reasoning_only_grace_nudge:
            "STOP THINKING. You already know what the problem is — so DELIVER. \
            If the task needs a change, make it NOW; if it needs an answer, write it \
            plainly. Do NOT go looking for an existing answer elsewhere on the machine, \
            and do NOT reason further. Just DO something NOW."
                .to_string(),
        // 3 (was 2): the strike budget now buys three nudges before the
        // thinking-disable flip, so the landing nudge gets two chances.
        reasoning_only_max_strikes: 3,
        reasoning_only_action: ReasoningOnlyAction::DisableThinking,
        disable_thinking_nudge: "Thinking has been disabled due to excessive reasoning. \
            You MUST now either call a tool or write your final answer. \
            Do NOT attempt to reason further. Just DO something NOW."
            .to_string(),
        // Judge failures fail OPEN (session 20260903_0cf95e79): fail-closed
        // blocked every legitimate turn-end when the judge had no client.
        judge_fail_open: true,
        // 32s: production judges exceeded 10s and even 20s (20260930_b81e3aec).
        judge_timeout_secs: 32,
        ..DefaultGuardConfig::default()
    }
}

/// Parse the CLI's reasoning-effort string; unknown values fall back to Medium.
pub(super) fn reasoning_effort_from(name: &str) -> ReasoningEffort {
    match name.to_lowercase().as_str() {
        "none" => ReasoningEffort::None,
        "low" => ReasoningEffort::Low,
        "medium" => ReasoningEffort::Medium,
        "high" => ReasoningEffort::High,
        "xhigh" => ReasoningEffort::XHigh,
        _ => {
            tracing::warn!(effort = name, "unknown reasoning effort, using Medium");
            ReasoningEffort::Medium
        }
    }
}

/// Map the product's `agent.throttle` settings onto the mechanism's knobs
/// (`phi_agent::ThrottleConfig`). Absent fields keep the mechanism
/// defaults; the feature is off unless `enabled` is true.
pub(super) fn throttle_config(
    settings: Option<&crate::model::config::ThrottleSettings>,
) -> phi_agent::ThrottleConfig {
    use phi_agent::ThrottleConfig;
    let Some(s) = settings else {
        return ThrottleConfig::default();
    };
    let mut cfg = ThrottleConfig::default();
    if let Some(v) = s.enabled {
        cfg.enabled = v;
    }
    if let Some(v) = s.burn_threshold {
        cfg.burn_threshold = v;
    }
    if let Some(v) = s.empty_turn_fires {
        cfg.empty_turn_fires = v;
    }
    if let Some(v) = s.pre_write_consecutive_burns {
        cfg.pre_write_consecutive_burns = v;
    }
    if let Some(v) = s.rearm_burn_count {
        cfg.rearm_burn_count = v;
    }
    if let Some(v) = s.rollback_steps {
        cfg.rollback_steps = v;
    }
    if let Some(v) = &s.contract {
        cfg.contract = v.clone();
    }
    if let Some(v) = &s.read_only_tools {
        cfg.read_only_tools = v.clone();
    }
    if let Some(v) = &s.read_only_commands {
        cfg.read_only_commands = v.clone();
    }
    if let Some(v) = &s.write_tools {
        cfg.write_tools = v.clone();
    }
    if let Some(v) = &s.trigger_model_patterns {
        cfg.trigger_model_patterns = v.clone();
    }
    if let Some(v) = s.max_rollbacks {
        cfg.max_rollbacks = Some(v);
    }
    cfg
}
