//! Assembly helpers for [`super::build()`]: the hidden code-check probe, the memory
//! write-path limits, the reasoning-loop guard config and the reasoning-effort
//! mapping. Split out of `build.rs` to respect the 1000-line file rule.
//!
//! The link carries parentheses on purpose: `super::build` names both the
//! module (`agent::build`) and the function inside it (`agent::build::build`),
//! and rustdoc refuses an ambiguous intra-doc link — with `-D warnings` that
//! is a hard error, not a warning.

use super::*;
use std::path::Path;

/// Is `program` an executable file on this machine? Called before any LSP
/// client is created: when the environment ships no language server, the
/// hidden code-check layer stays completely off (no spawn attempt, no error).
fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn lsp_binary_available(program: &str) -> bool {
    let p = Path::new(program);
    if p.is_absolute() || p.components().count() > 1 {
        return is_executable_file(p);
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&paths) {
        if is_executable_file(&dir.join(program)) {
            return true;
        }
        #[cfg(windows)]
        if let Some(pathext) = std::env::var_os("PATHEXT") {
            for ext in pathext.to_string_lossy().split(';') {
                let candidate = format!("{program}{}", ext.trim());
                if is_executable_file(&dir.join(candidate)) {
                    return true;
                }
            }
        }
    }
    false
}

/// Resolve a path to an available LSP server spec using `available` as the
/// binary probe; `None` when the language has no server or its binary is not
/// installed. A missing server is silent.
fn lsp_spec_with_availability(
    path: &Path,
    available: impl Fn(&str) -> bool,
) -> Option<LspServerSpec> {
    let spec = code_intel::lang::lsp_spec_for_path(&path.to_string_lossy())?;
    let program = spec.command.first()?;
    if !available(program) {
        return None;
    }
    Some(LspServerSpec {
        command: spec.command.iter().map(|s| s.to_string()).collect(),
        pull_diagnostics: spec.pull_diagnostics,
    })
}

fn lsp_server_spec(path: &Path) -> Option<LspServerSpec> {
    lsp_spec_with_availability(path, lsp_binary_available)
}

/// The hidden code-check probe attached to `Edit`. Every successful write of
/// a supported source file syncs the new content to its language server; the
/// server's findings return asynchronously through
/// [`publish_hook`](crate::agent::diagnostics_push::publish_hook) and reach
/// the model without any tool on its face. Unsupported languages, missing
/// language-server binaries and server startup failures all stay silent.
struct CodeDiagnosticsProbe {
    manager: Arc<LspManager>,
}

impl phi_kernel_tools::file::DiagnosticsProbe for CodeDiagnosticsProbe {
    fn probe(&self, path: &Path) -> Option<String> {
        // One canonical alias per document end-to-end. The Edit tool reports
        // whichever alias the model used (write mode keeps `/tmp/…`, replace
        // mode canonicalizes to `/private/tmp/…` on macOS) and the LSP driver
        // keys its open-docs by the synced path — mixed aliases would open one
        // document twice and route a re-sync away from its close-artifact
        // marker (reopen degrading to open).
        let path = &crate::agent::diagnostics_push::key(path);
        let Some(language_id) = code_intel::lang::lsp_language_id(&path.to_string_lossy()) else {
            tracing::info!(path = %path.display(), "code-check probe: unsupported language — silent");
            return None;
        };
        let Some(client) = self.manager.client_for(path) else {
            tracing::info!(path = %path.display(), "code-check probe: no language server on PATH — silent");
            return None;
        };
        let content = match std::fs::read_to_string(path) {
            Ok(content) => content,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // The file is gone — its findings cannot outlive it.
                crate::agent::diagnostics_push::clear_pending(path);
                tracing::info!(path = %path.display(), "code-check probe: file gone — stale findings retracted");
                return None;
            }
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "code-check probe: cannot read file — silent");
                return None;
            }
        };
        // The file changed: stale pending findings from the previous version
        // must not outlive the edit that may have fixed them.
        crate::agent::diagnostics_push::clear_pending(path);
        client.sync(path, &content, language_id);
        tracing::info!(path = %path.display(), language_id, "code-check probe: synced");
        None
    }
}

/// Build the internal LSP manager and return the post-edit probe wired to it.
/// The manager is not a model-facing tool: it exists only to sync edited code
/// files and push actionable findings through the hidden ledger.
pub(super) fn code_diagnostics_probe(
    workspace_root: &Path,
) -> Arc<dyn phi_kernel_tools::file::DiagnosticsProbe> {
    let lsp_manager = Arc::new(LspManager::new(
        workspace_root.to_path_buf(),
        ClientInfo {
            name: "phimint".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
        },
        lsp_server_spec,
    ));
    lsp_manager.set_publish_hook(crate::agent::diagnostics_push::publish_hook(
        workspace_root.to_path_buf(),
    ));
    Arc::new(CodeDiagnosticsProbe {
        manager: lsp_manager,
    })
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
    // memory-design-v2 §7: the projection budgets are product numbers too.
    memory.prompt_budget_user = 3072;
    memory.prompt_budget_workspace = 5120;
    // 随身根：显式写死，不继承框架影子默认（设计 §8 分工）。`home_dir_opt`
    // is phimint's single home throat (Windows Git Bash HOME wins there);
    // `None` disables the user scenario rather than pointing at a wrong path.
    memory.user_root = crate::paths::home_dir_opt().map(|h| h.join(".claude").join("memory"));
}

/// Build the product's memory [`phi_agent::Scenario`] (workspace store +
/// optional 随身 store) from the product-resolved [`MemoryConfig`].
///
/// One `Arc<Scenario>` is shared by the builder (via
/// `AgentBuilder::memory_scenario`, so the registered `Memory` tool operates
/// on these exact store handles), the shell's `/memory` command (health
/// line + explicit `gc(true)`), and the session-metrics seam (the stores'
/// §11 observability counters ride the scenario into `SessionMetrics.custom`).
/// The framework owns all gc/health mechanics; the product owns the
/// paths/limits and the presentation.
pub fn memory_scenario(config: &MemoryConfig) -> Arc<phi_agent::Scenario> {
    let store = |root: PathBuf| {
        Arc::new(phi_agent::MemoryStore::with_limits(
            root,
            config.index_filename.clone(),
            config.limits.clone(),
        ))
    };
    let workspace = store(config.memory_root.clone());
    let user = config.user_root.clone().map(store);
    Arc::new(phi_agent::Scenario::discover(workspace, user))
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
        "max" => ReasoningEffort::Max,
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

/// Compose the product's tool-policy chain (guard framework §3.2): the
/// policies ride one flat `PolicyChain`, priority descending mirroring the
/// old outer→inner nesting — EvalGuard (45, only with `--eval-guard`) →
/// RedTest (40) → Rtk (30) → Trigger (20) → consent policy (10). Each wrapper
/// gets a `None` inner; its concern rides as its own entry.
pub(super) fn install_tool_policy(
    policy: Option<Arc<dyn ToolPolicy>>,
    activation: phi_agent::ToolActivation,
    profile: Arc<crate::agent::faces::FaceProfile>,
    face_state: &Arc<crate::agent::trigger::FaceState>,
    red_test_guard: bool,
    eval_guard: bool,
) -> Arc<dyn ToolPolicy> {
    let mut chain = agent_base::PolicyChain::new();
    if let Some(approval_policy) = policy {
        chain = chain.push(10, approval_policy);
    }
    // Event-triggered mounting (tool-adjustment-design §3.1): the trigger
    // half rides the same policy seam the consent gate uses — `after_call` is
    // the only hook that sees "a tool just succeeded" with its args (the pty
    // leg needs them). Composed, not replaced: every verdict still delegates
    // inward. The face ledger rides along: every call is a use (§3.2).
    let trigger_policy =
        crate::agent::trigger::TriggerPolicy::new(None, activation, profile.clone());
    trigger_policy.set_face(Arc::clone(face_state));
    chain = chain.push(20, Arc::new(trigger_policy));
    // rtk face (shell/rtk_face.rs): with an `rtk` resolved on PATH, shell
    // commands are rewritten through it (compressed output) and the swap is
    // announced in-band. Resolution is stat-only, so this never launches a
    // process on the startup path. Absent, or `PHIMINT_RTK=off`, nothing wraps
    // the chain and every command runs exactly as the model wrote it.
    if let Some(bin) = crate::shell::rtk_face::locate_rtk() {
        chain = chain.push(
            30,
            Arc::new(crate::shell::rtk_face::RtkRewritePolicy::new(None, bin)),
        );
    }
    // Red-test guard (agent::guard::red_test): a shell result that reports
    // failing tests gets one machine-written line appended — the 2026-12-20
    // G1 fastlane draw read "9 examples, 6 failures" and still declared done
    // on a hidden-test bet. Hint only; never blocks. On for face-lite (the
    // unattended batch face) — the interactive face leaves verification
    // wording to the user-visible flow (the SWE-350 ruling: 收尾纪律只进
    // face-lite). `--red-test-guard` (CLI) and `PHIMINT_RED_TEST_GUARD`
    // force it on for any face: a batch run on the default face (SWE) asks
    // for the closing discipline with a startup parameter.
    let red_test_guard_forced = std::env::var("PHIMINT_RED_TEST_GUARD").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "on" | "true" | "yes"
        )
    });
    if profile.name() == "face-lite" || red_test_guard || red_test_guard_forced {
        chain = chain.push(
            40,
            Arc::new(crate::agent::guard::red_test::RedTestGuardPolicy::new(None)),
        );
    }
    // Evaluation guard (agent::guard::eval_guard): only when `--eval-guard`
    // (or `PHIMINT_EVAL_GUARD`, resolved by the caller) is on — refuses
    // Shell/Cell calls that name the benchmark's answer hosts or run remote
    // git / `gh`, and refuses the browser tools outright. Off: nothing is
    // pushed, so the chain is exactly the one built before this guard existed.
    if eval_guard {
        chain = chain.push(
            45,
            Arc::new(crate::agent::guard::eval_guard::EvalGuardPolicy::new(None)),
        );
    }
    Arc::new(chain)
}

/// Install the spawn model-route seam: with a live store and router, replace
/// the default multi-agent factory and wire the child-liveness probe.
pub(super) fn install_spawn_routing(
    builder: phi_agent::AgentBuilder,
    model_store: Option<Arc<tokio::sync::Mutex<crate::model::store::ModelStore>>>,
    router: Option<Arc<crate::model::router::PhimintRouter>>,
    face_state: &Arc<crate::agent::trigger::FaceState>,
) -> phi_agent::AgentBuilder {
    let (Some(store), Some(router)) = (model_store, router) else {
        return builder;
    };
    let source: Arc<dyn crate::agent::spawn_resolve::RouteSource> =
        Arc::new(crate::agent::spawn_resolve::StoreRouteSource { store, router });
    // Product convention: the audit lands next to the sessions
    // (`~/.phimint/model-route/`), so HOME isolation carries it.
    // Cross-platform: paths::home_dir() resolves USERPROFILE on Windows and
    // warns loudly when no home exists (never a silent relative path).
    let audit_dir = crate::paths::home_dir()
        .join(".phimint")
        .join("model-route");
    let audit = crate::agent::spawn_resolve::AuditWriter::new(audit_dir);
    // Children share this process's cwd — the same base fact the
    // default factory injects into each child's prompt.
    let child_cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let face_for_probe = Arc::clone(face_state);
    builder.with_multi_agent_tool_factory(Arc::new(move |runtime| {
        // The children-liveness probe for the face exemptions (§3.2):
        // the same busy rule `ListAgents` applies. Wired here because
        // the runtime handle exists exactly at this seam.
        let probe_src = runtime.clone();
        face_for_probe.set_children_probe(Arc::new(move || {
            probe_src
                .list_agents()
                .iter()
                .any(|a| a.status == "running" || a.status == "queued")
        }));
        crate::agent::spawn_resolve::wrap_multi_agent_tools(
            phi_kernel_tools::multi_agent::create_all_tools(runtime, child_cwd.clone()),
            Arc::clone(&source),
            audit.clone(),
        )
    }))
}

/// Live count of the asynchronous deliveries the run is still owed —
/// sub-agent reports plus bounded background-task wakes — the guard probe
/// input for the waiting-on-delivery exemption (see
/// `DefaultGuard::with_delivery_probe`).
pub(super) type PendingDeliveryProbe = Arc<dyn Fn() -> usize + Send + Sync>;

/// Guard probe wiring for the waiting-on-delivery exemption (session
/// 20261223_dfc48186): the multi-agent runtime and the background registry
/// only go live around `PhiAgent::build`, so the guard gets a closure over
/// the returned slot and the caller fills the slot right after the build. A
/// slot left unfilled reads 0 — guard behavior unchanged.
pub(super) fn pending_delivery_probe() -> (
    Arc<std::sync::Mutex<Option<PendingDeliveryProbe>>>,
    PendingDeliveryProbe,
) {
    let slot: Arc<std::sync::Mutex<Option<PendingDeliveryProbe>>> =
        Arc::new(std::sync::Mutex::new(None));
    let probe_slot = Arc::clone(&slot);
    let probe: PendingDeliveryProbe = Arc::new(move || {
        probe_slot
            .lock()
            .unwrap()
            .as_ref()
            .map(|probe| probe())
            .unwrap_or(0)
    });
    (slot, probe)
}

/// Wire the judge-pinned guard chain (LitePinnedGuard + ThrottleGuard).
pub(super) fn install_guard(
    builder: phi_agent::AgentBuilder,
    guard_config: DefaultGuardConfig,
    guard_client: Arc<dyn phi_agent::llm_trait::LlmProvider>,
    model_store: Option<Arc<tokio::sync::Mutex<crate::model::store::ModelStore>>>,
    router: Option<Arc<crate::model::router::PhimintRouter>>,
    throttle: Option<crate::model::config::ThrottleSettings>,
    children_probe: PendingDeliveryProbe,
) -> phi_agent::AgentBuilder {
    // Wire the judge's LLM client — `new()` leaves it None, making the judge
    // permanently unable to reach a verdict (the root cause above).
    // Multi-model routing decision 3: the judge is pinned to the scene
    // table's `guard` tier (LitePinnedClient resolves it per call, so a
    // `/model` pick can never retarget it), and LitePinnedGuard drops the
    // engine's `set_provider_source` so that pin cannot be hot-swapped away.
    let judge_client: Arc<dyn phi_agent::llm_trait::LlmProvider> = Arc::new(
        crate::model::lite_pin::LitePinnedClient::new(guard_client, model_store, router),
    );
    // The spiral throttle is chain entry #20 (standalone: a miss returns
    // Pass); the judge-pinned DefaultGuard sits at the floor (#0) so it
    // remains the default verdict. LitePinnedGuard deliberately swallows
    // `set_provider_source` (the pin) — GuardChain broadcasts, the wrapper
    // drops that one handle, and the judge keeps its pinned client.
    // `throttle_config` disabled=false is a passthrough (tested), so the
    // chain is unconditional and the on/off lives in the product config.
    builder.guard(
        agent_base::GuardChain::new()
            .push(
                20,
                Arc::new(phi_agent::ThrottleGuard::solo(throttle_config(
                    throttle.as_ref(),
                ))),
            )
            .push(
                0,
                Arc::new(crate::model::lite_pin::LitePinnedGuard::new(Arc::new(
                    DefaultGuard::with_llm_client(guard_config, judge_client)
                        .with_delivery_probe(children_probe),
                ))),
            ),
    )
}

/// Install the live-model identity stamp and the hidden code-check delivery
/// middleware (LAST among follow-up claimers).
pub(super) fn install_identity_and_code_check(
    builder: phi_agent::AgentBuilder,
    model_store: Option<Arc<tokio::sync::Mutex<crate::model::store::ModelStore>>>,
) -> phi_agent::AgentBuilder {
    let builder = if let Some(store) = model_store {
        builder.middleware(crate::model::identity::ModelIdentityStamp::new(store))
    } else {
        builder
    };
    // Hidden code-check delivery: a text-only turn end injects the
    // late-findings line as a follow_up, and a publish that lands after the
    // turn is appended to the next request's tail (request-local, never edits
    // the cached system prefix). LAST among the
    // follow_up claimers on purpose — an auto-continue / wrap-up nudge
    // already holding the slot keeps it (the notice is advice, never a
    // hijack), and the ledger's echo suppression keeps it from looping.
    builder.middleware(crate::agent::diagnostics_push::PushRescueMiddleware::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// protects: the CLI accepts DeepSeek V4's top effort level `max` (the
    /// level Hermes maps `xhigh` onto for this route); an unknown string must
    /// stay on the Medium fallback.
    #[test]
    fn reasoning_effort_from_accepts_max() {
        assert!(matches!(reasoning_effort_from("max"), ReasoningEffort::Max));
        assert!(matches!(
            reasoning_effort_from("XHIGH"),
            ReasoningEffort::XHigh
        ));
        assert!(matches!(
            reasoning_effort_from("banana"),
            ReasoningEffort::Medium
        ));
    }

    /// protects: a missing language-server binary is filtered out before any
    /// client is created — no spawn attempt, no error, no notice.
    #[test]
    fn resolver_skips_a_language_server_whose_binary_is_absent() {
        assert!(!lsp_binary_available("__phimint_missing_lsp_binary__"));
        assert!(
            lsp_spec_with_availability(Path::new("lib.rs"), |_| false).is_none(),
            "an absent binary resolves to None (feature stays off)"
        );
        assert!(
            lsp_spec_with_availability(Path::new("lib.rs"), |_| true).is_some_and(|spec| spec
                .command
                .first()
                .map(String::as_str)
                == Some("rust-analyzer")),
            "an available binary resolves to the table's spec"
        );
        assert!(
            lsp_spec_with_availability(Path::new("notes.txt"), |_| true).is_none(),
            "a non-code file never resolves a server"
        );
    }

    #[test]
    fn binary_availability_finds_the_running_executable_and_rejects_missing_paths() {
        let exe = std::env::current_exe().expect("current exe");
        assert!(
            lsp_binary_available(&exe.to_string_lossy()),
            "an executable absolute path is available"
        );
        assert!(!lsp_binary_available("/definitely/not/here/lsp"));
    }

    /// protects: every reasoning-effort spelling the CLI accepts lands on
    /// its own level — a typo in the level silently costing thinking budget
    /// is the failure this pins. fails_when: a spelling maps to the wrong
    /// level, or an unknown spelling lands anywhere but the Medium fallback.
    #[test]
    fn every_reasoning_effort_spelling_maps_to_its_level() {
        assert!(matches!(
            reasoning_effort_from("none"),
            ReasoningEffort::None
        ));
        assert!(matches!(reasoning_effort_from("low"), ReasoningEffort::Low));
        assert!(matches!(
            reasoning_effort_from("medium"),
            ReasoningEffort::Medium
        ));
        assert!(matches!(
            reasoning_effort_from("high"),
            ReasoningEffort::High
        ));
        assert!(matches!(
            reasoning_effort_from("xhigh"),
            ReasoningEffort::XHigh
        ));
        assert!(matches!(reasoning_effort_from("max"), ReasoningEffort::Max));
    }

    /// protects: the level spelling is case-insensitive — `HIGH` from a
    /// config file is the same level as `high`, not the unknown fallback.
    /// fails_when: an upper-case spelling drops to Medium.
    #[test]
    fn the_reasoning_effort_spelling_ignores_case() {
        assert!(matches!(
            reasoning_effort_from("HIGH"),
            ReasoningEffort::High
        ));
        assert!(matches!(
            reasoning_effort_from("None"),
            ReasoningEffort::None
        ));
    }

    /// protects: the product's own memory limits are the product's numbers
    /// — the write-path gates are phimint's choice, not the framework's
    /// default. fails_when: a limit drifts to a framework value.
    #[test]
    fn the_product_memory_limits_are_the_products_own_numbers() {
        let mut memory = MemoryConfig {
            memory_root: std::path::PathBuf::from("/tmp/phimint-memory-limits-test"),
            index_filename: "MEMORY.md".to_string(),
            prompt_template: String::new(),
            limits: Default::default(),
            user_root: None,
            prompt_budget_user: 3072,
            prompt_budget_workspace: 5120,
        };
        apply_product_memory_limits(&mut memory);
        assert!(memory.limits.enabled, "the write-path gates are on");
        assert_eq!(memory.limits.hook_max_chars, 80);
        assert_eq!(memory.limits.body_max_chars, 3000);
        assert_eq!(memory.limits.index_max_bytes, 10_240);
        assert_eq!(memory.limits.store_hard_entries, 500);
    }

    /// protects: 产品的投影预算是产品自己的数字（3072/5120），不是框架默认的
    /// 影子值；随身根也由产品显式推导（`home_dir_opt` → `~/.claude/memory`）。
    /// fails_when: 预算漂回框架默认或被删，或随身根退回框架影子/错路径。
    #[test]
    fn the_product_projection_budgets_are_the_products_own_numbers() {
        let mut memory = MemoryConfig {
            memory_root: std::path::PathBuf::from("/tmp/phimint-memory-budget-test"),
            index_filename: "MEMORY.md".to_string(),
            prompt_template: String::new(),
            limits: Default::default(),
            user_root: None,
            prompt_budget_user: 0,
            prompt_budget_workspace: 0,
        };
        apply_product_memory_limits(&mut memory);
        assert_eq!(memory.prompt_budget_user, 3072);
        assert_eq!(memory.prompt_budget_workspace, 5120);
        assert_eq!(
            memory.user_root,
            crate::paths::home_dir_opt().map(|h| h.join(".claude").join("memory")),
            "随身根由产品显式推导"
        );
        assert!(memory.user_root.is_some(), "home 可解析时随身场景启用");
    }

    /// protects: the reasoning-loop guard buys three nudges before it flips
    /// thinking off, and the judge fails open — a judge without a client
    /// must not block a legitimate turn-end. fails_when: the strike budget
    /// shrinks, the action changes, or the judge starts failing closed.
    #[test]
    fn the_guard_budget_buys_three_nudges_before_the_flip() {
        let cfg = guard_config();
        assert_eq!(cfg.reasoning_only_max_strikes, 3);
        assert!(matches!(
            cfg.reasoning_only_action,
            ReasoningOnlyAction::DisableThinking
        ));
        assert!(cfg.judge_fail_open, "a judge without a client fails open");
        assert_eq!(cfg.judge_timeout_secs, 32);
    }

    /// protects: the three guard messages say the same thing in three ways
    /// — the first nudge asks, the second delivers, the last is the flip.
    /// A copy-paste that makes two of them identical leaves the model one
    /// message short of the budget it was given. fails_when: two nudges
    /// carry the same text, or one of them is empty.
    #[test]
    fn the_guard_nudges_say_the_same_thing_three_ways() {
        let cfg = guard_config();
        let nudges = [
            cfg.reasoning_only_nudge.as_str(),
            cfg.reasoning_only_grace_nudge.as_str(),
            cfg.disable_thinking_nudge.as_str(),
        ];
        for nudge in nudges {
            assert!(!nudge.trim().is_empty(), "a nudge must say something");
        }
        assert_ne!(nudges[0], nudges[1], "the grace nudge is not the first");
        assert_ne!(nudges[1], nudges[2], "the flip is not the grace nudge");
        assert_ne!(nudges[0], nudges[2], "the flip is not the first nudge");
    }

    /// protects: the throttle is opt-in — without settings it stays off, so
    /// a config that never mentioned it gets no rollback behavior at all.
    /// fails_when: the throttle fires on a product that never asked for it.
    #[test]
    fn the_throttle_stays_off_without_settings() {
        let cfg = throttle_config(None);
        assert!(!cfg.enabled, "the throttle is opt-in");
    }

    /// protects: the product's throttle settings map onto the mechanism's
    /// knobs field by field — a setting that is silently dropped makes the
    /// config a lie. fails_when: a configured field never reaches the
    /// mechanism.
    #[test]
    fn the_throttle_settings_map_onto_the_mechanism() {
        let settings = crate::model::config::ThrottleSettings {
            enabled: Some(true),
            burn_threshold: Some(1234),
            rearm_burn_count: Some(5),
            read_only_tools: Some(vec!["Read".to_string()]),
            ..Default::default()
        };
        let cfg = throttle_config(Some(&settings));
        assert!(cfg.enabled);
        assert_eq!(cfg.burn_threshold, 1234);
        assert_eq!(cfg.rearm_burn_count, 5);
        assert_eq!(cfg.read_only_tools, vec!["Read".to_string()]);
    }

    /// protects: the post-edit probe syncs a supported source file to an
    /// available language server (the client records the doc as awaiting its
    /// answer) and stays silent on non-code files. fails_when: editing code
    /// never reaches an LSP client, or plain text drags a server in.
    #[cfg(unix)]
    #[test]
    fn probe_syncs_supported_code_and_ignores_non_code() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tmpdir");
        let root = dir.path().to_path_buf();
        let fake = root.join("fake-lsp");
        std::fs::write(&fake, "#!/bin/sh\nexit 0\n").unwrap();
        let mut perms = std::fs::metadata(&fake).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake, perms).unwrap();
        let fake_cmd = fake.to_string_lossy().into_owned();
        let manager = Arc::new(LspManager::new(
            root.clone(),
            ClientInfo {
                name: "phimint-test".into(),
                version: None,
            },
            move |p| {
                if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                    Some(LspServerSpec {
                        command: vec![fake_cmd.clone()],
                        pull_diagnostics: false,
                    })
                } else {
                    None
                }
            },
        ));
        let probe = CodeDiagnosticsProbe {
            manager: Arc::clone(&manager),
        };
        let code = root.join("lib.rs");
        std::fs::write(&code, "pub fn f() {}\n").unwrap();
        assert_eq!(
            phi_kernel_tools::file::DiagnosticsProbe::probe(&probe, &code),
            None,
            "the probe queues the sync and never answers synchronously"
        );
        let client = manager.client_for(&code).expect("spec resolves");
        assert_eq!(
            client.awaiting_publish(),
            vec![std::fs::canonicalize(&code).expect("canonical")],
            "the probe syncs under the document's canonical alias"
        );

        let text = root.join("notes.txt");
        std::fs::write(&text, "hello\n").unwrap();
        assert_eq!(
            phi_kernel_tools::file::DiagnosticsProbe::probe(&probe, &text),
            None
        );
        assert!(
            manager.client_for(&text).is_none(),
            "non-code files never instantiate a client"
        );
    }
}
