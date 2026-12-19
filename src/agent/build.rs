use super::code_road::RootMarkedIds;
#[cfg(feature = "code-exec")]
use super::code_road::{CellSessions, CodeRoadEngine, code_artifacts_dir, code_exec_journal};
use super::prompt::{compose_system_prompt_for, token_budget_suffix};
use super::spill::HubSpillSink;
use super::subagents::child_multi_agent_config;
use super::*;
use phi_kernel_tools::task_input::TaskInputTool;

pub use super::build_support::apply_product_memory_limits;
use super::build_support::{guard_config, reasoning_effort_from, register_diagnostics};

/// Build a phimint agent bound to `workspace_root`.
///
/// `build` output: the agent plus the shared handles the shell keeps alive.
pub type BuildOutput = (
    PhiAgent,
    Arc<SkillResolver>,
    Arc<SkillTelemetry>,
    Arc<BackgroundTaskRegistry>,
    Arc<crate::tools::canvas::CanvasActivity>,
    Arc<crate::agent::trigger::FaceState>,
);

/// `base_agent_builder` already registers the file tools (read/write/edit/list).
/// We add the shell, search, and repo-map tools ourselves — none of them
/// are part of `base_agent_builder` (the phi CLI registers shell manually too).
///
/// `skill_dirs` are the directories scanned for skills; they feed both the
/// system-prompt catalog and the returned resolver (the `/skill` slash
/// command). Parameterized so tests can point the scan at a fixture directory.
///
/// Returns `(PhiAgent, SkillResolver)` — the resolver powers the `/skill` slash
/// command in the TUI loop.
///
/// Builder-style constructor: a params struct is a post-release refactor.
/// `async` because the code-exec engine handshakes its worker at construction.
/// The tool-road face of [`build_with_code_exec`] (today's shipped behavior).
///
/// `model_store` mounts the live-model identity stamp (`None` skips it —
/// tests that never swap models don't need the section on the wire); the
/// store is the session-state source of truth a `/model` pick updates.
/// `router` is the scene table the spawn resolver and the judge pin resolve
/// against (`None` skips both mounts — see `build_with_code_exec`).
#[allow(clippy::too_many_arguments)]
pub async fn build(
    llm_client: Arc<dyn phi_agent::llm_trait::LlmProvider>,
    approval: Arc<dyn ApprovalHandler>,
    policy: Option<Arc<dyn ToolPolicy>>,
    shell_timeout_ms: u64,
    workspace_root: PathBuf,
    thinking_budget: u64,
    reasoning_effort: &str,
    model: String,
    skill_dirs: Vec<PathBuf>,
    token_budget_opts: Option<TokenBudgetOptions>,
    model_store: Option<Arc<tokio::sync::Mutex<crate::model::store::ModelStore>>>,
    router: Option<Arc<crate::model::router::PhimintRouter>>,
    wrap_up: crate::agent::wrap_up::WrapUpNudgeConfig,
    // The tool-face profile (tool-face-profiles-design): which tools ride
    // the wire, which are named-only, which mount on events. `face-default`
    // is the shipped face; `face-lite` the unattended batch face.
    profile: std::sync::Arc<crate::agent::faces::FaceProfile>,
    // The LLM first-byte watchdog — the product's resolved `agent.llm_ttfb_timeout_secs`
    // (`None` = the engine's shipped default, 600 s).
    ttfb_timeout: Option<std::time::Duration>,
    // The spiral throttle's product settings (`agent.throttle`, face-gated
    // by `ThrottleSettings::for_face` in `main`): `None`/off = passthrough.
    throttle: Option<crate::model::config::ThrottleSettings>,
) -> Result<BuildOutput> {
    build_with_code_exec(
        CodeExecMode::Tool,
        None,
        llm_client,
        approval,
        policy,
        shell_timeout_ms,
        workspace_root,
        thinking_budget,
        reasoning_effort,
        model,
        skill_dirs,
        token_budget_opts,
        model_store,
        router,
        None,
        wrap_up,
        profile,
        ttfb_timeout,
        None,
        throttle,
    )
    .await
}

/// [`build()`] with the code road chosen at the assembly point (M3 T10d layer ③):
/// `code_exec.mode` decides what code wiring this runtime gets, and `interact`
/// is the act road's interaction slot — armed per session by `shell_wire`'s
/// boot closure with that session's `ask_user` picker queue.
#[allow(clippy::too_many_arguments)]
pub async fn build_with_code_exec(
    code_road: impl Into<super::code_road::RoadPlan>,
    // Consumed only by the act road's mount; the no-engine build (layer ②)
    // has no act road to arm.
    #[cfg_attr(not(feature = "code-exec"), allow(unused_variables))] interact: Option<
        Arc<phi_agent_tui::InteractSlot>,
    >,
    llm_client: Arc<dyn phi_agent::llm_trait::LlmProvider>,
    approval: Arc<dyn ApprovalHandler>,
    policy: Option<Arc<dyn ToolPolicy>>,
    shell_timeout_ms: u64,
    workspace_root: PathBuf,
    thinking_budget: u64,
    reasoning_effort: &str,
    model: String,
    skill_dirs: Vec<PathBuf>,
    token_budget_opts: Option<TokenBudgetOptions>,
    model_store: Option<Arc<tokio::sync::Mutex<crate::model::store::ModelStore>>>,
    // The scene table both live-model mounts resolve against: the spawn
    // resolver's default tier and the judge's pin read it per call. `None`
    // (tests) keeps the framework's default multi-agent factory and the
    // unpinned judge client.
    router: Option<Arc<crate::model::router::PhimintRouter>>,
    // Whether the run can write right now, for the verify gate. A **probe**,
    // not a flag: the approval mode is a live switch (Shift+Tab), so this is
    // re-read every turn. `None` means "writes are always possible" (tests
    // have no switch to consult).
    _writes_possible: Option<crate::agent::gate::WritesProbe>,
    // The wrap-up nudge's window and off switch — the product's resolved
    // config (CLI over `config.json` over the measured default, see
    // `WrapUpNudgeConfig::resolve`). Mounted as-is below.
    wrap_up: crate::agent::wrap_up::WrapUpNudgeConfig,
    // The tool-face profile (see `faces`): the face's buckets, trigger rows
    // and behavior overrides. Everything the old `agent.tool_face.deny`
    // subtracted is now declared here.
    profile: std::sync::Arc<crate::agent::faces::FaceProfile>,
    // The LLM first-byte watchdog (`agent.llm_ttfb_timeout_secs`) — how long
    // one request may wait for the provider's first byte before it is cut
    // into a retryable error. `None` = the engine's shipped default (600 s).
    ttfb_timeout: Option<std::time::Duration>,
    // Per-run turn cap (`execution_max_turns`): the headless runner's
    // `--max-turns`. `None` = the shipped backstop (256). `Some(n)` replaces
    // it so a benchmark budget (`--max-turns 300`) actually reaches the
    // engine.
    max_turns: Option<u32>,
    // The spiral throttle's product settings (see `build()`); mapped to the
    // mechanism's knobs by `build_support::throttle_config`.
    throttle: Option<crate::model::config::ThrottleSettings>,
) -> Result<BuildOutput> {
    // The backend rides along with the mode; a bare `CodeExecMode` (tests,
    // `build()`) converts to the plan its mode implies.
    let code_road: super::code_road::RoadPlan = code_road.into();

    // Skills catalog (skill-injection design D1): the resolver must exist
    // BEFORE the builder — the catalog joins the system prompt at build time,
    // not after the agent is constructed. Wrapped in Arc so the `skill` tool
    // and the TUI's `/` path share one instance.
    // The shared active-skill set rides along on the resolver: phimint marks
    // names at activation/resume, the tool and catalog consult the same set
    // (single-injection guard, survey P4).
    let skill_active = ActiveSkillSet::default();
    let skill_resolver =
        Arc::new(SkillResolver::from_dirs(&skill_dirs).with_active_set(skill_active));
    let skill_telemetry = Arc::new(SkillTelemetry::new());

    // Canvas liveness for the browser tool face: created here (the middleware
    // needs it at build time), bound per session by `run`, read before
    // every LLM call. See `browser_face`.
    let canvas_activity = Arc::new(crate::tools::canvas::CanvasActivity::new());

    // The session's tool-mount state (tool-adjustment-design §3.1): shared by
    // the trigger policy, the rotation hook below and `tool_search` — one
    // activation ledger for all three openers.
    let activation = phi_agent::ToolActivation::new();

    // Background task registry: shared between LocalShellTool, TaskOutputTool,
    // TaskCancelTool, and the TUI tick loop.
    let bg_registry = BackgroundTaskRegistry::new(4); // max 4 concurrent bg tasks

    // The face-maintenance ledger (tool-adjustment-design §3.2): turn clock,
    // per-tool last use, the dirty flag — the exit side's one state. Owns a
    // clone of the mount ledger and the bg registry for its exemption table.
    let face_state = Arc::new(crate::agent::trigger::FaceState::new(
        activation.clone(),
        Some(Arc::clone(&bg_registry)),
        profile.clone(),
    ));
    // Shell-output overflow sink (G3): mounted with the code-exec engine's
    // artifact store below — registration runs first, so the sink starts
    // unmounted and every spill before (or without) a mount keeps the plain
    // truncation marker.
    let spill_sink = Arc::new(HubSpillSink::new());
    if !skill_resolver.is_empty() {
        tracing::info!(
            count = skill_resolver.len(),
            names = %skill_resolver.skill_names().join(", "),
            "loaded skills for /skill command"
        );
    }
    // Same-name skills whose content drifted apart: the later directory won
    // (last-wins unchanged), but the shadowing is no longer silent (G1b).
    for shadow in skill_resolver.shadowed_names() {
        tracing::warn!(
            name = %shadow.name,
            shadowed = ?shadow.shadowed_path,
            winning = ?shadow.winning_path,
            "duplicate skill name with different content — later dir won"
        );
    }
    // The live session's storage scope: one shared, re-pointable handle for
    // every session-keyed tree (rotation archive, notes, code journal,
    // captures). Frozen copies of the session id kept writing the abandoned
    // bootstrap session's directories after a mid-session `/resume` switch
    // (2026-11-04); `Wire::session_boot` re-points this one handle per
    // session and everything below follows.
    let session_scope = token_budget_opts.as_ref().map(|opts| {
        Arc::new(SessionScope::new(
            opts.base_dir.clone(),
            opts.session_id.clone(),
        ))
    });

    // Code road engine assembly (codexec-design §11, M3 T10d layer ③),
    // hoisted above prompt composition (提示面同源, sdk-assembly §3.4): the
    // act prompt's ns seed is `prompt_face()` of the very builder that will
    // install the packs — one pack list, one declaration source. The
    // `code-exec` feature compiles the whole block out (layer ②): no
    // feature, no engine in the binary. Config mode decides which code
    // wiring this runtime gets; without a session context
    // (`token_budget_opts` — always Some in real runs) nothing mounts. The
    // engine itself is built later, once the agent builder exists to
    // receive the tool/backend.
    #[cfg(feature = "code-exec")]
    let code_engine: Option<CodeRoadEngine> =
        match (code_road.mode.resolved(), session_scope.as_ref()) {
            (CodeExecMode::Off, _) | (_, None) => None,
            (CodeExecMode::Tool, Some(scope)) => {
                // M2 road: `code_cell` on the tool-call protocol. The whole step
                // already passes phimint's approval gate (`code_cell` classifies
                // Sensitive — see approval.rs), so the cell's own mechanics ride
                // it; what the step cannot express on its own is a *device*
                // effect, so the device pack's methods carry their own consent
                // posture (posture B: reads and pointer moves flow, every
                // mutating input asks a human — see `desk_consent`).
                let limits = Limits::default();
                let engine = ExecutorBuilder::new(code_exec_journal(scope)?)
                    .with_policy(ConsentPolicy::tool_road())
                    .with_limits(limits)
                    .with_ns(PhiNsShell::builtin())
                    .with_artifacts(code_artifacts_dir(scope));
                // desk.* unmounted — see the note at the factory above.
                // The consent bridge: a held device action reaches the human
                // through the product's approval popup — the same queue, mode
                // switch and ledger a tool call uses. No bridge (no slot) means
                // a held action stays a hold: fail-closed, never a silent run.
                // One handle for both ends (the engine's mount and the
                // factory's fallback engine), so a standing grant the human
                // gives is remembered by the same bridge.
                let consent = interact
                    .as_ref()
                    .map(|slot| Arc::new(ConsentBridge::new(Arc::clone(slot))));
                let engine = match consent.as_ref() {
                    Some(bridge) => {
                        engine.with_consent(Arc::clone(bridge) as Arc<dyn InteractionBridge>)
                    }
                    None => engine,
                };
                Some(CodeRoadEngine::Tool {
                    engine,
                    limits,
                    consent,
                })
            }
            (CodeExecMode::Act, Some(scope)) => {
                // M3 road: text turns are code steps through the action backend
                // (T10c). No tool-gate approval sits on this road, so the engine
                // policy IS the human gate: a cell's own mechanics ride (the
                // journal audits every effect), and every external-effect class
                // suspends to the consent popup through the interaction channel —
                // `sh.run` today, `desk.*` now that the device pack mounts (the
                // device methods follow the same posture as the tool road —
                // reads and pointer moves flow, mutating input asks), the net
                // pack when it installs. The `ExecCtxBridge` is one handle on
                // both ends: long-lived in the engine, armed per step by the
                // adapter. (The single resident executor pins this session's
                // journal/captures paths for the life of the process — the
                // act road has no per-session factory to re-point; see the
                // Tool road's `CellSessions`.)
                let bridge = Arc::new(ExecCtxBridge::new());
                let limits = Limits::default();
                let engine = ExecutorBuilder::new(code_exec_journal(scope)?)
                    .with_policy(ConsentPolicy::act_road())
                    .with_limits(limits)
                    .with_ns(PhiNsShell::builtin())
                    .with_artifacts(code_artifacts_dir(scope))
                    .with_interaction(bridge.clone());
                // desk.* unmounted — see the note at the factory above.
                Some(CodeRoadEngine::Act {
                    engine,
                    limits,
                    bridge,
                })
            }
        };

    // The QuickJS fallback replaces the whole codexec assembly: no worker
    // process, no namespace packs, no journal. It only ever serves the tool
    // road — the act road needs a full interpreter, so `resolve_backend`
    // never resolves JS for it.
    #[cfg(feature = "code-exec-js")]
    let code_engine: Option<CodeRoadEngine> =
        match (code_road.backend_or_default(), session_scope.as_ref()) {
            (Some(crate::shell::file_face::CodeBackend::Js), Some(scope)) => {
                Some(CodeRoadEngine::JsTool {
                    tool: Arc::new(codexec_js::JsCellTool::new(
                        Arc::new(crate::agent::js_host::PhimintHostCalls::new(
                            code_artifacts_dir(scope),
                        )),
                        codexec_js::Limits::default(),
                    )),
                })
            }
            // Python, or no session scope: whatever the match above decided.
            _ => code_engine,
        };

    // The ns seed the act section splices in — the engine's own face, or
    // nothing when no engine mounts (off road / no session context /
    // kill-switch build).
    #[cfg(feature = "code-exec")]
    let ns_face = code_engine
        .as_ref()
        .map(CodeRoadEngine::prompt_face)
        .unwrap_or_default();
    #[cfg(not(feature = "code-exec"))]
    let ns_face = String::new();

    // The file-op face key (`file_face`): the code road's engine really
    // assembled — tool (`code_cell`) or act alike, and the startup probe has
    // already guaranteed a Python for it. With no engine (off road,
    // kill-switch build, no session context) there is no code vehicle to
    // manage and the triad is the only face left.
    #[cfg(feature = "code-exec")]
    let code_engine_live = code_engine.is_some();
    #[cfg(not(feature = "code-exec"))]
    let code_engine_live = false;

    let mut system_prompt =
        compose_system_prompt_for(&skill_resolver, code_road.mode, &ns_face, &profile);
    // The roster: which capabilities are named but not mounted. Same split as
    // Claude Code — the prompt says what exists, `tool_search` says how to
    // open it. Rendered from the same profile the candidate table below
    // walks (one declaration, every reader — `deferred::roster`).
    system_prompt.push_str(&super::deferred::roster(&profile));

    // Keep a handle for the guard below — `llm_client` itself is moved into the
    // builder here.
    let guard_client = Arc::clone(&llm_client);

    // The verify gate's shared evidence ledger (design §5.3): the `verify` tool
    // records what it ran and whether it passed — it is the only component that
    // knows the exit code — and `agent::gate` reads freshness at hand-back time.
    // One instance for both, or the gate could never see the tool's evidence.
    let verify_ledger = Arc::new(std::sync::Mutex::new(
        crate::verify_ledger::EvidenceLedger::new(),
    ));
    {
        // Whether this workspace has a compile layer is asked LIVE, not
        // snapshotted at startup: a session that starts in an empty directory
        // creates the project it later compiles, and a startup answer kept the
        // gate asleep for the whole session (dogfood 20261113_02a8f11b — the
        // gate never woke, so a hand-back passed with no green light behind
        // it). `false` switches the gate to its honest "nothing to verify
        // against" path instead of nagging for a verification that cannot
        // exist.
        //
        // Resolved, not table-looked-up: a project can supply its own command
        // even when the language table has none for it (a Makefile `check`
        // target, `.phimint.toml`). See `code_intel::lang::resolve_verify_command`.
        let probe_root = workspace_root.clone();
        let probe = crate::verify_ledger::CompileLayerProbe::new(move || {
            code_intel::lang::resolve_verify_command(&probe_root).is_some()
        });
        verify_ledger
            .lock()
            .expect("verify ledger lock poisoned")
            .set_compile_layer_probe(probe);
        // The startup answer stays in the log for the trail — the probe
        // re-asks later, so the two may differ.
        let resolved = code_intel::lang::resolve_verify_command(&workspace_root);
        tracing::info!(
            workspace = %workspace_root.display(),
            has_compile_layer = resolved.is_some(),
            verify_command = resolved.as_ref().map(|v| v.command.as_str()).unwrap_or(""),
            verify_command_source = resolved.as_ref().map(|v| v.source.label()).unwrap_or(""),
            "verify gate: workspace compile layer at startup"
        );
    }

    // Token-budget context management: when enabled, use window rotation +
    // history/notes tools instead of LLM-based summarization.
    let mut tool_output_cap = 4_000usize;
    let builder = if let Some(ref tb_opts) = token_budget_opts {
        // Append context management instructions to system prompt — the
        // face-aware render (a face without `notes_write` loses its teaching).
        system_prompt.push_str(&token_budget_suffix(&profile));

        let builder = base_agent_builder_no_compression(
            llm_client,
            vec!["target".to_string(), "node_modules".to_string()],
        );

        // Register TokenBudgetCompactor. `budget` is WORK ROOM — space above
        // the window's fixed base (system prompt + boilerplate), which the
        // core estimates here ONCE from the just-composed prompt. Reminder /
        // buffer thresholds scale proportionally (20% / 10%).
        let tb_config = TokenBudgetConfig::with_work_budget(tb_opts.budget);
        let core = TokenBudgetCore::new(tb_config, Some(&system_prompt));
        tracing::info!(
            work_budget = core.config().work_budget,
            base_overhead = core.base_overhead(),
            hard_limit = core.hard_limit(),
            "token-budget window rotation enabled"
        );

        // v4 A-side: the user asked for a budget below the viability floor.
        // Don't silently swallow it — surface the clamp (and the true
        // minimum) to the TUI at startup (run.rs reads the notice).
        if core.config().work_budget > tb_opts.budget {
            let notice = format!(
                "token-budget {} below viable minimum {} (system prompt ~{}); \
                 clamped. Mechanical handoff active; expect window rotation. \
                 Recommended >= {}",
                tb_opts.budget,
                core.config().work_budget,
                core.base_overhead(),
                TokenBudgetConfig::default().work_budget,
            );
            crate::shell::context_rotation::set_clamp_notice(notice.clone());
            tracing::warn!("{}", notice);
        }

        // v4 B-side: bound one tool result to a third of the work room
        // (session 20260909_e7053736: untruncated 3-4k-token reads at a
        // 6.5k room left space for exactly one). The kernel tools already
        // self-truncate to `ToolContext::max_output_chars` — lowering the
        // builder cap is the whole mechanism, no wrapper needed. Chars ≈
        // tokens × 4 (the estimator's Latin rate). The cap is a tool-output
        // diet knob (2026-12-19 L1: halving tool-output history cut the
        // spiral burn 3/6 → 0/6; smart head+tail matched the crude cut) —
        // 4k ≈ the phi-agent default; the old 16k "comfort" cap let shell
        // floods fill the history and feed the spiral.
        tool_output_cap = 4_000.min(core.max_result_tokens().saturating_mul(4));

        // The shared scope every session-keyed store resolves its paths
        // through — built from the same token-budget options the engine
        // assembly above consumed (the invariant `expect` names is
        // construction-order airtight: both derive from `token_budget_opts`).
        let scope = session_scope
            .clone()
            .expect("session scope exists iff token-budget options exist");

        let compactor = Arc::new(TokenBudgetCompactor::new(
            core,
            Arc::clone(&scope),
            "main".to_string(),
        ));
        compactor.set_rotation_face(Arc::clone(&face_state));

        // Store globally so the TUI can check reset_count
        crate::shell::context_rotation::set_global_compactor(Arc::clone(&compactor));

        // Register history + notes tools — "profile 含则注册": a name the
        // face lacks never registers (the rotation family's own names —
        // `history`, `notes_read`, `notes_write` — decide each).
        let history_store = Arc::new(HistoryStore::new_scoped(Arc::clone(&scope)));
        let notes_store = Arc::new(NotesStore::new_scoped(Arc::clone(&scope), "main"));

        let mut builder = builder.context_compactor(compactor);
        for tool in create_history_tools(history_store) {
            if profile.has(tool.name()) {
                builder = builder.register_tool_arc(Arc::from(tool));
            }
        }
        for tool in create_notes_tools(Arc::clone(&notes_store)) {
            if profile.has(tool.name()) {
                builder = builder.register_tool_arc(Arc::from(tool));
            }
        }
        // `write_handoff` — the structured window-handoff writer (the ONE
        // structured write path, review F1). Trigger bucket: off the wire at
        // init, mounted at rotation with the look-back tools (the profile's
        // `window_rotation` row — re-pinned 2026-12-07).
        if profile.has("write_handoff") {
            builder = builder.register_tool_arc(Arc::new(
                phi_kernel_tools::context_rotation::WriteHandoffTool::new(notes_store),
            ));
        }
        builder
    } else {
        base_agent_builder_with_excludes(
            llm_client,
            vec!["target".to_string(), "node_modules".to_string()],
        )
    };

    // Inject the agent instruction files (CLAUDE.md / AGENTS.md, user-level
    // + project-level) into the system prompt. Composed here instead of via
    // the builder's `agent_instructions_paths` so the load can dedup
    // same-content files and label every section with its source file name.
    let system_prompt = match super::instructions::load_agent_instructions(&workspace_root) {
        Some(instructions) => format!("{system_prompt}\n\n---\n\n{instructions}"),
        None => system_prompt,
    };

    let builder = builder
        .system_prompt(system_prompt)
        .approval_handler(approval)
        // Session numbering is process-global (a host and its sub-agents are
        // several engines in one process — per-engine counters handed every
        // one of them a "session 1"), and the host's own sessions carry the
        // `root` mark the code-cell factory reads to pick the right policy.
        .session_id_generator(Arc::new(RootMarkedIds))
        // The LLM first-byte watchdog (`agent.llm_ttfb_timeout_secs`).
        .apply_if(ttfb_timeout, |b, timeout| b.llm_ttfb_timeout(timeout))
        // phimint already injects the skill catalog in compose_system_prompt --
        // agent-works' LazySkillPrompter must not append a second "## Available Skills".
        .disable_skill_prompt_injection();
    // The memory block (tools + guidance) is one face: the template teaches
    // the family as a unit, so a face without the whole `memory_*` family
    // gets no block (`FaceProfile::memory_off`) instead of a prompt that
    // names tools the face took away.
    let builder = if profile.memory_off() {
        builder
    } else {
        builder
            // Persistent auto-memory (Phase 9c): Claude Code compatible storage at
            // `~/.claude/projects/<slug>/memory/` (slug = this workspace path), so
            // phimint and Claude Code share one memory directory. At build time the
            // framework registers the four `memory_*` tools and appends the memory
            // guidance after the agent-instructions section.
            //
            // The template is ours, not `CLAUDE_COMPATIBLE_TEMPLATE`: upstream
            // substitutes the whole MEMORY.md index into the always-on prompt, and
            // a one-line-per-memory list reads as an itinerary. Ours points at
            // `memory_list` instead. Storage, tools and the rest of the guidance
            // are unchanged.
            .memory_config({
                let mut memory = MemoryConfig::claude_compatible(&workspace_root);
                memory.prompt_template = crate::agent::prompt::MEMORY_PROMPT_TEMPLATE.to_string();
                // Product-override entry for the write-path limits (design §12):
                // the framework owns the mechanism + defaults; phimint tunes the
                // numbers here. This is the one product-controlled point — a
                // `[memory]` config section / CLI flag / env feeds these fields.
                apply_product_memory_limits(&mut memory);
                memory
            })
    };
    let builder = builder
        // base_agent_builder caps tool output at 4000 chars and REJECTS (rather
        // than truncates) anything larger. That is too small to read a normal
        // source file — read_file's own default limit is 2000 *lines*, so a
        // ~100-line file already overflows the char cap. Raise it to fit a few
        // hundred lines; the system prompt tells the agent to paginate beyond.
        // (Token-budget mode lowers it further — see tool_output_cap above.)
        .max_tool_output_chars(tool_output_cap)
        // 闸2 withhold threshold (C 域 §3.2): half the cap — the negotiable
        // zone (cap/2, cap] is real, over-cap output still dies at 闸3.
        .tool_output_withhold_threshold(tool_output_cap / 2)
        // Purpose declaration (C 域 §3.1): the classification table decides
        // which calls declare why; the kernel injects at the definition throat.
        .purpose_policy(crate::tools::display_class::purpose_policy());
    // Tool-face registrations ("profile 含则注册"): a name the profile does
    // not carry never registers — `trim_to_face` below is the belt for the
    // names phi-agent's base builder registers unconditionally
    // (`update_plan`, `view_image`).
    let mut face_tools: Vec<Arc<dyn phi_agent::Tool>> = Vec::new();
    if profile.has("execute_command") {
        face_tools.push(Arc::new(
            LocalShellTool::new(shell_timeout_ms)
                .with_registry(bg_registry.clone())
                .with_spill(spill_sink.clone()),
        ));
    }
    if profile.has("task_output") {
        face_tools.push(Arc::new(
            TaskOutputTool::new(bg_registry.clone()).with_spill(spill_sink.clone()),
        ));
    }
    if profile.has("task_cancel") {
        face_tools.push(Arc::new(TaskCancelTool::new(bg_registry.clone())));
    }
    // task_input (interaction P1): feed a running PTY task's terminal.
    // The answer policy is the spec table (PromptPolicy's product fields);
    // cache-tier sends ask through the session's interaction slot — the
    // live approval popup. Without a slot (tests) the cache tier fails
    // closed and only deterministic auto-tier answers flow.
    if profile.has("task_input") {
        face_tools.push(Arc::new({
            let base = TaskInputTool::new(bg_registry.clone());
            match &interact {
                Some(slot) => {
                    base.with_interact(Arc::clone(slot) as Arc<dyn phi_agent::InteractionChannel>)
                }
                None => base,
            }
        }));
    }
    if profile.has("search") {
        face_tools.push(Arc::new(RipgrepTool::new(workspace_root.clone())));
    }
    if profile.has("repo_map") {
        face_tools.push(Arc::new(RepoMapTool::new(workspace_root.clone())));
    }
    // web_fetch (D2, tool-adjustment-design §2.6): the reading half of the
    // web trio — deferred like the rest of the web family.
    if profile.has("web_fetch") {
        face_tools.push(Arc::new(crate::tools::web_fetch::WebFetchTool::new()));
    }
    // verify gate, mechanism half (design §5.2): spawn the project's
    // compile-level check directly and record the real exit code in the
    // shared ledger. It is the only component that can mint a green light,
    // which is what lets `agent::gate` never have to trust a claim.
    if profile.has("verify") {
        face_tools.push(Arc::new(crate::tools::verify::VerifyTool::new(
            workspace_root.clone(),
            Arc::clone(&verify_ledger),
        )));
    }
    let mut builder = builder;
    for tool in face_tools {
        builder = builder.register_tool_arc(tool);
    }
    // The skill machinery mounts together: the `skill` tool (skill-injection
    // D2, model-initiated body loader) plus the per-turn catalog refresh
    // (M3a — in-place swap of the catalog section before each LLM call). A
    // face without `skill` gets neither: the tool would be trimmed below
    // anyway, but the middleware is not a tool and would keep recomposing a
    // catalog the face dropped.
    let builder = if profile.has("skill") {
        builder
            .register_tool(SkillTool::new(
                Arc::clone(&skill_resolver),
                Arc::clone(&skill_telemetry),
            ))
            .middleware(crate::shell::skills::SkillCatalogRefreshMiddleware::new(
                Arc::clone(&skill_resolver),
            ))
    } else {
        builder
    };
    let mut builder = builder
        // File-op faces (file_face): a dead code road drops `code_cell` from
        // the wire, and the `PHIMINT_FILE_TOOL_FACE=code` rollback drops the
        // triad while code owns file work — registered unconditionally, a
        // no-op on the off road and the kill-switch build.
        .middleware(crate::shell::file_face::FileToolFaceMiddleware::new(
            code_engine_live,
            crate::shell::file_face::code_owns_file_tools(),
        ))
        // Reply-language anchor (agent::language): re-derive the user's
        // language from the conversation before every LLM call and keep one
        // `<reply-language>` region in the system message — a current-state
        // refresh like the catalog above, so a long session drowning in
        // English tool output cannot pull the reply away from the user's own
        // words. LAST of the prompt mutators on purpose: the browser
        // tool-face surgery swallows trailing non-heading content into its
        // region, so an anchor registered earlier would be eaten before the
        // model sees it. Stateless (derived from messages) — resume, rotation
        // and a baked skill prompt all heal on the next call.
        .middleware(crate::agent::language::LanguageAnchorMiddleware)
        // verify gate, policy half (design §5.4): refuse to hand back code that
        // has no *fresh* green light behind it. `max_nudges = 1` is deliberate
        // (D1) — one interception per user message at most, then a visible
        // marker instead of a loop, so this can never spend more than a single
        // extra turn and never competes with `DefaultGuard` for the floor
        // (see the control-flow note in `agent::gate`).
        // OFF (2026-11-16, kept off as policy 2026-11-20): verification is
        // advice, not a gate — a hand-back trusts "report outcomes faithfully".
        // The miss this guard is for (done said over code never rebuilt after
        // the last edit) costs the user one round-trip; a misfire costs whole
        // sessions (20261116_31d16970: 261 turns over one real `cargo check`
        // error), and the miss shrinks as models improve while the friction
        // does not. Dormant, not deleted — restore with the parked prompt
        // rules in `src/agent/tests/prompt.rs` if the tail shows up again.
        // .middleware(crate::agent::gate::VerifyGateMiddleware::new(...))
        // Wrap-up nudge: the mirror of `reasoning_only_nudge`. That one fires
        // when the model thinks without acting; this one fires when it acts
        // without saying anything — a run of turns whose reply text is empty.
        // Session 20261115_39c267a3 ran 45 of those and never reported. Nudge
        // once per user message, advisory not a stop order. The window is the
        // product's (`wrap_up` — CLI/config), not a hard-coded number: a
        // one-shot task turns the whole nudge off.
        .middleware(crate::agent::wrap_up::WrapUpNudgeMiddleware::new(wrap_up))
        // A generous ceiling, not a pacing knob: `execution_max_turns` only
        // drives `MaxTurnsNudgeMiddleware` near the cap, which is a last resort,
        // not the "say something" nudge. That one is `WrapUpNudgeMiddleware`
        // (the silent-turn window above), so this stays a backstop against a
        // runaway loop. A caller that sets its own budget (headless
        // `--max-turns`) replaces the ceiling, not the nudge.
        .execution_max_turns(max_turns.unwrap_or(256));

    // The LSP-backed `diagnostics` tool + its publish hook: the whole leg
    // (server processes included) belongs to the face that names it.
    if profile.has("diagnostics") {
        builder = register_diagnostics(
            builder,
            &workspace_root,
            activation.clone(),
            profile.clone(),
        );
    }

    // 设计域撤出 (tool-adjustment-design §2.6, B-4, 2026-12-05): browser_* and
    // canvas_* leave the core tool face — not mounted, not named, not gone
    // (the phi-tools/CDP code stays in the library for the plugin-layer
    // return). The child exclusion list stays as a parameter for the day a
    // non-core face comes back.
    let browser_tool_names: Vec<String> = Vec::new();

    // Code road attachment: the engine was assembled above (its face already
    // seeded the act prompt); here it lands on the agent builder — the
    // `code_cell` tool (M2 road) or the CodeAct action backend (M3 road).
    #[cfg(feature = "code-exec")]
    if let Some(code_engine) = code_engine {
        match code_engine {
            CodeRoadEngine::Tool {
                engine,
                limits,
                consent,
            } => {
                // One resident engine per session, pooled behind the tool (M2
                // tool road): the host session keeps the `AllowAll` executor
                // this eager build produced (it doubles as the startup probe),
                // and every sub-agent session opens its own audit-sealed
                // read-only engine on first use — see `CellSessions`.
                let face = engine.prompt_face();
                let executor = engine
                    .build(move |registry| PythonWorker::spawn(registry, limits))
                    .await
                    .context("code-exec engine must assemble")?;
                // Shell overflow spills share this engine's artifact store.
                if let Some(hub) = executor.registry().artifacts() {
                    spill_sink.mount(hub);
                }
                let scope = session_scope
                    .clone()
                    .context("code-exec needs a session context")?;
                let factory = CellSessions::new(scope, limits, face, executor, consent);
                if profile.has(phi_agent::code_cell::TOOL_NAME) {
                    builder = builder.register_tool(CodeCellTool::per_session(
                        phi_agent::code_cell::TOOL_NAME,
                        Arc::new(factory),
                    ));
                }
            }
            // The face profile still decides visibility: a profile that drops
            // `code_cell` drops the JS backend too, exactly as it drops the
            // Python one.
            #[cfg(feature = "code-exec-js")]
            CodeRoadEngine::JsTool { tool } => {
                if profile.has(phi_agent::code_cell::TOOL_NAME) {
                    builder = builder.register_tool_arc(tool);
                }
            }
            CodeRoadEngine::Act {
                engine,
                limits,
                bridge,
            } => {
                let executor = engine
                    .build(move |registry| PythonWorker::spawn(registry, limits))
                    .await
                    .context("code-exec engine must assemble")?;
                // Shell overflow spills share this engine's artifact store.
                if let Some(hub) = executor.registry().artifacts() {
                    spill_sink.mount(hub);
                }
                // The observation face wears the same cap the tool road's
                // render does — one model-face budget, both roads.
                builder = builder.action_backend(Box::new(
                    CodeActExecutor::new(executor, bridge).with_observation_cap(tool_output_cap),
                ));
                if let Some(slot) = interact {
                    // Human time is unbounded on this product (the run's
                    // cancel token is the guard) — phimint's TUI shape.
                    builder = builder.interaction(slot).interaction_timeout(None);
                }
            }
        }
    }

    // Single construction point for the child multi-agent config — moved
    // below to AFTER the last tool registration (see the call site): the
    // per-kind whitelist manifest (D 域 #17) is computed from the roster and
    // must see every business tool. `has_policy` is captured here because
    // `policy` is consumed by the approval wiring below.
    let has_policy = policy.is_some();

    // Event-triggered mounting (tool-adjustment-design §3.1): the trigger
    // half rides the same policy seam the consent gate uses — `after_call` is
    // the only hook that sees "a tool just succeeded" with its args (the pty
    // leg needs them). Composed, not replaced: every verdict still delegates
    // inward, and `has_policy` above keeps its original meaning. The face
    // ledger rides along: every call is a use (§3.2).
    let trigger_policy =
        crate::agent::trigger::TriggerPolicy::new(policy, activation.clone(), profile.clone());
    trigger_policy.set_face(Arc::clone(&face_state));
    let trigger_policy: Arc<dyn ToolPolicy> = Arc::new(trigger_policy);
    // rtk face (shell/rtk_face.rs): with an `rtk` resolved on PATH, shell
    // commands are rewritten through it (compressed output) and the swap is
    // announced in-band. Resolution is stat-only, so this never launches a
    // process on the startup path. Absent, or `PHIMINT_RTK=off`, nothing wraps
    // the chain and every command runs exactly as the model wrote it.
    let policy: Option<Arc<dyn ToolPolicy>> = Some(match crate::shell::rtk_face::locate_rtk() {
        Some(bin) => Arc::new(crate::shell::rtk_face::RtkRewritePolicy::new(
            Some(trigger_policy),
            bin,
        )),
        None => trigger_policy,
    });

    // Spawn model-route seam (multi-model routing decision 1): with the live
    // model store and the scene table in hand, replace the default
    // multi-agent factory so the spawn tool's `model` argument is resolved at
    // the seam — a tier token dies here and never reaches the wire. Without
    // either handle (tests) the framework's default factory stands.
    if let (Some(store), Some(router)) = (model_store.clone(), router.clone()) {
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
        let face_for_probe = Arc::clone(&face_state);
        builder = builder.with_multi_agent_tool_factory(Arc::new(move |runtime| {
            // The children-liveness probe for the face exemptions (§3.2):
            // the same busy rule `list_agents` applies. Wired here because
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
        }));
    }

    // A policy is what makes approval meaningful (see approval.rs). Only `ask`
    // and `deny` modes carry a consent policy; `auto` carries the trigger half
    // alone (inner `None` = every call approved without consulting the
    // handler — same as unset, plus event mounting).
    if let Some(p) = policy {
        builder = builder.tool_policy(p);
    }

    let guard_config = guard_config();
    // Wire the judge's LLM client — `new()` leaves it None, making the judge
    // permanently unable to reach a verdict (the root cause above).
    // Multi-model routing decision 3: the judge is pinned to the scene
    // table's `guard` tier (LitePinnedClient resolves it per call, so a
    // `/model` pick can never retarget it), and LitePinnedGuard drops the
    // engine's `set_provider_source` so that pin cannot be hot-swapped away.
    let judge_client: Arc<dyn phi_agent::llm_trait::LlmProvider> =
        Arc::new(crate::model::lite_pin::LitePinnedClient::new(
            guard_client,
            model_store.clone(),
            router.clone(),
        ));
    // The spiral throttle wraps the chain (2026-12-19): enabled=false is a
    // pure passthrough (tested), so the wrap is unconditional and the
    // on/off lives in the product config (`agent.throttle`).
    builder = builder.guard(phi_agent::ThrottleGuard::new(
        Arc::new(crate::model::lite_pin::LitePinnedGuard::new(Arc::new(
            DefaultGuard::with_llm_client(guard_config, judge_client),
        ))),
        super::build_support::throttle_config(throttle.as_ref()),
    ));

    // Face maintenance (tool-adjustment-design §3.2): the turn clock and the
    // idle sweep. BEFORE the nudges on purpose — it only touches mount state.
    builder = builder.middleware(crate::agent::trigger::FaceMaintenance::new(Arc::clone(
        &face_state,
    )));
    // Max turns nudge: firm message on the last 3 turns before the hard limit.
    builder = builder.middleware(MaxTurnsNudgeMiddleware::new(MaxTurnsNudgeConfig {
        threshold: 3,
        message: "You have nearly exhausted your turn budget. \
            Stop all tool calls immediately and provide your final answer now. \
            Summarize what was accomplished and any remaining tasks."
            .to_string(),
    }));

    // Repeat-tool limit: break poll loops — repeated identical tool calls.
    // Nudge at 5 identical calls (per fingerprint, cumulative per run);
    // hard-block at 10 (discards pending calls, forces text-only summary).
    builder = builder.middleware(RepeatToolLimitMiddleware::new(
        RepeatToolLimitConfig::default(),
    ));

    // Live-model identity stamp: names the store's current main model on the
    // outgoing system message before every LLM call, so "what model am I" is
    // answerable after a mid-session `/model` swap (the swap lands on the
    // wire but the context never said so — feedback 2026-11-07).
    if let Some(store) = model_store {
        // The identity tool the stamp routes "which model are you" to (the
        // tool result is fresh context — history cannot pre-fill it).
        if profile.has("current_model") {
            builder = builder.register_tool(crate::tools::current_model::CurrentModel::new(
                Arc::clone(&store),
            ));
        }
        builder = builder.middleware(crate::model::identity::ModelIdentityStamp::new(
            store,
            profile.clone(),
        ));
    }

    // Diagnostics-push rescue (tool-adjustment-design §3.7): a text-only
    // turn end injects the late-findings line as a follow_up. LAST among
    // the follow_up claimers on purpose — an auto-continue / wrap-up nudge
    // already holding the slot keeps it (the rescue is advice, never a
    // hijack), and the ledger's echo suppression keeps it from looping.
    builder = builder.middleware(crate::agent::diagnostics_push::PushRescueMiddleware::new());

    // Tool face (tool-adjustment-design §1.3): the init face is fixed — mount
    // what this shape of work reaches for, name the rest, and let events mount
    // the trigger-bucket tools. The candidates are rendered here because
    // this is the only place that holds the tool instances. Growing the
    // mounted set takes an explicit decision: the pinned count lives in
    // `src/agent/tests/tool_face.rs`. Everything the profile puts outside
    // `resident` gets its Deferred mark and joins the opener's catalog.
    let mut candidates = Vec::new();
    for name in profile
        .deferred()
        .iter()
        .map(|entry| entry.name.as_str())
        .chain(profile.triggered())
    {
        match builder.defer_tool(name) {
            Some(definition) => candidates.push((
                name.to_string(),
                phi_agent::ToolExposure::Deferred,
                definition,
            )),
            // Not registered *yet* is fine — the mark holds and the shared
            // catalog below fills in when a late registration lands (the
            // memory tools register inside `PhiAgent::build`). A roster entry
            // that never registers is a lie the pin tests catch, not this warn.
            None => tracing::debug!(tool = name, "deferred tool not registered yet"),
        }
    }
    let tool_search = phi_agent::ToolSearch::new(activation.clone(), candidates);
    let mut builder = builder
        .with_tool_activation(activation)
        // The rename batch's migration story (tool-adjustment-design §3.8):
        // a call to a retired name fails naming its replacement.
        .with_renames(
            [
                ("activate_tool", "tool_search"),
                ("add_tool", "tool_register"),
                ("read_image", "view_image"),
                ("search_content", "search"),
                ("notes_read_file", "notes_read"),
                ("notes_write_file", "notes_write"),
            ]
            .into_iter()
            .map(|(old, new)| (old.to_string(), new.to_string()))
            .collect(),
        );
    // The opener itself rides only faces that name it ("profile 含则
    // 注册"); the Deferred marks above hold regardless.
    if profile.has("tool_search") {
        builder = builder.register_tool_arc(tool_search.clone());
    }

    // Single construction point for the child multi-agent config (the
    // has_policy argument picks the permission mode; the write switch is
    // fully open since T11 — see the function docs). The child roster is the
    // explicit `CHILD_ROSTER` table (tool-adjustment-design §3.6) — no longer
    // derived from live registration, so a bucket move can never silently
    // strip a child face. A face without `spawn_agent` disables the whole
    // feature (`enabled: false` = no multi-agent tools AND no multi-agent
    // prompt section — the trim below is then belt-and-braces).
    let mut ma_config = child_multi_agent_config(
        has_policy,
        &browser_tool_names,
        tool_output_cap,
        tool_output_cap / 2,
    );
    // A child's menu mirrors the host's face: drop every name the profile
    // does not declare. The roster stays explicit (a bucket move must not
    // strip a child), but a custom `--profile` face that keeps `spawn_agent`
    // while dropping (say) `web_fetch` may not promise it — the spawn
    // whitelist resolves a promised name nowhere and every spawn dies
    // (incident 20261210_3244686c, one face narrower).
    for set in ma_config.child_tool_whitelist.values_mut() {
        set.retain(|t| profile.has(t));
    }
    if profile.subagents_off() {
        ma_config.enabled = false;
    }
    builder = builder.with_multi_agent(ma_config);

    let effort = reasoning_effort_from(reasoning_effort);

    let agent = PhiAgent::build(
        builder,
        PhiAgentConfig {
            enable_thinking: true,
            thinking_budget: Some(thinking_budget),
            thinking_effort: effort,
            model,
            ..PhiAgentConfig::default()
        },
    )?;

    // Tool-face enforcement ("profile 含则注册"): trim the registry to the
    // profile after the build's late registrations — `update_plan`,
    // `view_image`, the `memory_*` and multi-agent families all land inside
    // `PhiAgent::build`, and phi-agent's base builder registers the first
    // two unconditionally (no opt-out). The two later birth sites consult
    // the profile where their tools are born (`ask_user` at the session
    // boot in `shell::wire`, `tool_register` in `main`).
    profile.trim_to_face(&agent.runtime().tools_mut()).await;

    // Late-registered tools (the multi-agent tools register inside
    // `PhiAgent::build`; `tool_register` and the canvas trio mount even later) were
    // not among the candidates the opener was built with. Hand it the
    // registry's shared deferred-definition catalog so every roster name stays
    // openable — session 20261121_f984398e had `close_agent` come back
    // "not mountable". The catalog keeps filling as later registrations land.
    if profile.has("tool_search") {
        tool_search.set_deferred_defs(agent.runtime().tools_mut().read().await.deferred_defs());
    }

    Ok((
        agent,
        skill_resolver,
        skill_telemetry,
        bg_registry,
        canvas_activity,
        face_state,
    ))
}
