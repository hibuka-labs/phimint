//! The product side of the shell seam (T7c): every [`phi_agent_tui`] fn slot
//! phimint fills in, in one place.
//!
//! The shell owns the mechanism — the event loop, the turn pump, the picker
//! and approval machinery; what a phimint session *means* behind each seam is
//! assembled here and handed over as data ([`phi_agent_tui::ShellSpec`]) plus
//! live objects ([`phi_agent_tui::ShellHandles`]). The split rule (charter
//! §4.5-1): mechanism in the shell, wording and policy here.
//!
//! The design-canvas panel (the M1–M3 cluster) is the one seam with real
//! per-session state behind it. Its split follows the old single-loop
//! ordering exactly: everything that touches the click mailbox runs on the
//! shell's thread inside the sync [`tick`](Wire::tick) closure (so key
//! handling and the drain can never race), and only the await points — the
//! live-handle poll, the envelope push, the consent follow-ups — move to
//! short-lived tasks.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use phi_agent::{ApprovalItem, Scenario, Tool};
use phi_agent_tui::{
    PanelTick, PromptSource, ReopenHook, RouteOutcome, SessionBoot, SessionBootFn, SessionEndFn,
    SkillBridge, SkillRebakeFn, SkillRouteFn, SubmitHook, Synthetic, TickFacts, TickOut,
};
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::mpsc;

use crate::agent;
use crate::shell::canvas_host::{self, AnswerFacts, CanvasHost, ConsentLauncher, ConsentOutcome};
use crate::shell::click_mailbox::ClickMailbox;
use crate::shell::skills::{
    ActiveSkillEntry, SkillResolver, SkillScope, SkillTelemetry, append_active_skills,
    load_active_skills, save_active_skills, sync_active_set,
};
use crate::tools::canvas::{CanvasActivity, new_canvas_tools};

// The fn slots live in their own module (the wire itself is about the
// per-session canvas kit); they are re-exported here so the shell and the
// product keep one import path.
pub use crate::shell::wire_slots::{
    boot_hint, consent_probe, notice_probe, resume_hint, session_io, startup_notices, tips_slot,
    title_slot, update_slot, vision_probe,
};
// ── Skill routing (skill-lifetime v3) ───────────────────────────────────

/// Per-session skill bookkeeping shared by the two skill closures: where the
/// active list lives (`active_skills.json`), the pristine build-time prompt
/// to bake from, and the list itself.
#[derive(Default)]
struct SkillState {
    session_dir: Option<PathBuf>,
    bake_base: Option<String>,
    active: Vec<ActiveSkillEntry>,
}

// ── The design-canvas panel ─────────────────────────────────────────────

/// How often the tick asks the tools layer for the live canvas handle (a
/// rebind replaces the handle; the poll is de-duped and never blocks).
const HANDLE_POLL: Duration = Duration::from_millis(100);

/// Per-session panel state. Everything here is touched either on the shell's
/// thread (the mailbox and the flags below) or from short-lived tasks (the
/// handle cache); the two never nest their locks.
struct PanelShared {
    // Live-canvas cache, maintained by the handle-poll task.
    live: Option<Arc<phi_canvas::Canvas>>,
    events: Option<mpsc::UnboundedReceiver<phi_canvas::CanvasEvent>>,
    subscribed: Option<Arc<phi_canvas::Canvas>>,
    check_in_flight: bool,
    last_check: Instant,
    // A rebind replaced the canvas: the mailbox's per-screen bookkeeping
    // belongs to the old one — the tick rebuilds it before draining.
    needs_mailbox_reset: bool,
    // The click mailbox (shell-thread only: tick + submit hook).
    mailbox: ClickMailbox,
    // Root-turn falling edge, latched by the tick for its own falling-edge
    // block (one tick's worth of skew is the old loop's own ordering).
    turn_fell: bool,
    // Notes from the spawned async bits (a failed reopen), drained per tick.
    notes: Vec<String>,
}

impl PanelShared {
    fn new() -> Self {
        Self {
            live: None,
            events: None,
            subscribed: None,
            check_in_flight: false,
            // Start throttled-out so the first tick polls immediately.
            last_check: Instant::now()
                .checked_sub(HANDLE_POLL)
                .unwrap_or_else(Instant::now),
            needs_mailbox_reset: false,
            mailbox: ClickMailbox::new(),
            turn_fell: false,
            notes: Vec::new(),
        }
    }
}

/// One session's canvas kit, re-armed by the boot closure and taken by the
/// end closure. All handles are `Arc`, so clones cross into tasks cheaply.
#[derive(Clone)]
struct SessionKit {
    canvas_tools: Arc<phi_canvas::CanvasTools>,
    canvas_host: Arc<CanvasHost>,
    shared: Arc<Mutex<PanelShared>>,
}

/// The current session's `(session_id, base_dir)`, shared so the command side
/// (which has no `ExternalState`) can locate `session_metrics.json`. A `std`
/// mutex: one short write per session boot, sync reads, never held across an
/// await. Cloned into both `Wire` (writes on `session_boot`) and the command
/// table (reads on `/tools`).
#[derive(Clone, Default)]
pub struct SessionPointer(Arc<Mutex<Option<(String, PathBuf)>>>);

impl SessionPointer {
    /// Re-point at the session the shell just booted (`/resume` switches
    /// included).
    pub fn set(&self, session_id: &str, base_dir: &Path) {
        *self.0.lock().unwrap() = Some((session_id.to_string(), base_dir.to_path_buf()));
    }

    /// The live session's directory: `base_dir/sessions/<id>`. `None` before
    /// the first boot.
    pub fn session_dir(&self) -> Option<PathBuf> {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .map(|(id, base)| base.join("sessions").join(id))
    }
}

/// The product's per-process wire: assembled once in `main` from the live
/// handles, handing the shell each spec slot and runtime closure.
pub struct Wire {
    resolver: Arc<SkillResolver>,
    telemetry: Arc<SkillTelemetry>,
    skill: Mutex<SkillState>,
    activity: Arc<CanvasActivity>,
    interact_slot: Arc<phi_agent_tui::InteractSlot>,
    /// The tool-face profile (`--profile`): consulted at the `AskUser`
    /// birth site in the session boot and by the prompt fallbacks (see
    /// `crate::agent::faces`).
    profile: std::sync::Arc<crate::agent::faces::FaceProfile>,
    /// The live session's pointer: `session_boot` re-points it each iteration
    /// so the command side can read the running session's metrics file.
    session_pointer: SessionPointer,
    kit: Mutex<Option<SessionKit>>,
    reopen_gate: AsyncMutex<()>,
    dirty: Arc<AtomicBool>,
    /// The browser opener the canvas host launches through.
    ///
    /// Injectable so a test that boots a real session never pops a browser:
    /// the Ctrl+B reopen path calls the real opener, and a `cargo test` run
    /// would otherwise leave the developer a tab per reopen test (pointing at
    /// a canvas server that the test has already shut down). Production wires
    /// the real opener; tests wire a recorder.
    opener: Arc<dyn Fn(&str) -> crate::tools::browser::LaunchOutcome + Send + Sync>,
    /// The prompt style resolved at engine build (the fallback composer uses
    /// the same style the live engine was built with).
    prompt_style: crate::agent::PromptStyle,
    /// The evaluation guard resolved at engine build (`--eval-guard` /
    /// `PHIMINT_EVAL_GUARD`): the fallback composer must append the same
    /// evaluation-integrity rule the engine's prompt carries.
    eval_guard: bool,
    /// The product memory scenario (the same `Arc<Scenario>` the `Memory` tool
    /// and `/memory` operate on): `session_custom` folds its §11 counters into
    /// `SessionMetrics.custom.memory`. Attached after construction via
    /// [`attach_memory`](Wire::attach_memory); `None` omits the key.
    memory: Mutex<Option<Arc<Scenario>>>,
}

impl Wire {
    /// Build the wire. `resolver`/`telemetry` are the skill catalog's shared
    /// instances (the `Skill` tool and the `/` path consult the same set);
    /// `activity` is the browser tool-face liveness probe; `interact_slot` is
    /// the act road's interaction slot, armed per session with that session's
    /// `AskUser` picker queue; `profile` is the tool-face profile.
    #[allow(clippy::too_many_arguments)] // wiring constructor — one arg per shared registry, same shape as `with_opener`
    pub fn new(
        resolver: Arc<SkillResolver>,
        telemetry: Arc<SkillTelemetry>,
        activity: Arc<CanvasActivity>,
        interact_slot: Arc<phi_agent_tui::InteractSlot>,
        profile: std::sync::Arc<crate::agent::faces::FaceProfile>,
        session_pointer: SessionPointer,
        prompt_style: crate::agent::PromptStyle,
        eval_guard: bool,
    ) -> Arc<Self> {
        Self::with_opener(
            resolver,
            telemetry,
            activity,
            interact_slot,
            profile,
            session_pointer,
            prompt_style,
            eval_guard,
            Arc::new(crate::tools::browser::launch_browser),
        )
    }

    /// Build the wire with a caller-chosen browser opener.
    ///
    /// The opener is the single point where the design canvas reaches the
    /// user's browser. A test that boots a session passes a recorder instead
    /// of the real one, so a `cargo test` run never opens a browser window.
    #[allow(clippy::too_many_arguments)]
    pub fn with_opener(
        resolver: Arc<SkillResolver>,
        telemetry: Arc<SkillTelemetry>,
        activity: Arc<CanvasActivity>,
        interact_slot: Arc<phi_agent_tui::InteractSlot>,
        profile: std::sync::Arc<crate::agent::faces::FaceProfile>,
        session_pointer: SessionPointer,
        prompt_style: crate::agent::PromptStyle,
        eval_guard: bool,
        opener: Arc<dyn Fn(&str) -> crate::tools::browser::LaunchOutcome + Send + Sync>,
    ) -> Arc<Self> {
        Arc::new(Self {
            resolver,
            telemetry,
            skill: Mutex::new(SkillState::default()),
            activity,
            interact_slot,
            profile,
            session_pointer,
            kit: Mutex::new(None),
            reopen_gate: AsyncMutex::new(()),
            dirty: Arc::new(AtomicBool::new(false)),
            opener,
            prompt_style,
            eval_guard,
            memory: Mutex::new(None),
        })
    }

    /// Attach the product memory scenario so the session-metrics seam
    /// (`session_custom`) includes its observability snapshot under
    /// `SessionMetrics.custom.memory` (memory-design-v2 §11). The same
    /// `Arc<Scenario>` is shared with the `Memory` tool and `/memory`.
    pub fn attach_memory(self: &Arc<Self>, scenario: Arc<Scenario>) {
        *self.memory.lock().expect("memory scenario slot poisoned") = Some(scenario);
    }

    /// The prompt fallback: the pristine build-time prompt (everything the
    /// builder injected — catalog, token-budget suffix, CLAUDE.md, memory
    /// index) for the case the runtime holds none.
    pub fn prompt_source(self: &Arc<Self>) -> PromptSource {
        let resolver = Arc::clone(&self.resolver);
        let profile = self.profile.clone();
        let style = self.prompt_style;
        let eval_guard = self.eval_guard;
        PromptSource {
            fallback: Arc::new(move || {
                agent::compose_system_prompt_styled_guarded(&resolver, &profile, style, eval_guard)
            }),
        }
    }

    /// The skill surface: route (slash resolution + scope dispatch), rebake
    /// (resume), and the telemetry/summary feeds.
    pub fn skill_bridge(self: &Arc<Self>) -> SkillBridge {
        let wire = Arc::clone(self);
        let route: SkillRouteFn = Arc::new(move |input: &str| {
            let resolved = wire.resolver.resolve_with_meta(input);
            let Some(r) = resolved else {
                return RouteOutcome::Turn {
                    input: input.to_string(),
                };
            };
            // Canonical name straight from SKILL.md — no string parse.
            wire.telemetry.record_slash(&r.name);
            // Session-scope turns submit the RAW command: `$ARGUMENTS` reach
            // the model through it, and the body is already baked into the
            // prompt below. Turn-scope skills inject the resolved body as an
            // ephemeral user message instead (the shell strips it from memory
            // and persistence at turn end).
            if r.scope == SkillScope::Turn {
                return RouteOutcome::Ephemeral {
                    input: r.body.clone(),
                };
            }
            let mut state = wire.skill.lock().unwrap();
            let entry = ActiveSkillEntry {
                name: r.name.clone(),
                body: r.body.clone(),
            };
            if let Some(existing) = state.active.iter_mut().find(|e| e.name == entry.name) {
                // Re-trigger: refresh the `$ARGUMENTS` substitution.
                existing.body = entry.body;
            } else {
                state.active.push(entry);
            }
            // Single-injection guard (survey P4): the `Skill` tool and catalog
            // must see the name the moment its body goes into the prompt.
            sync_active_set(wire.resolver.active(), &state.active);
            // Re-bake from the pristine build-time prompt: append-only, so
            // re-triggers stay idempotent and builder-injected sections
            // (CLAUDE.md / memory / token-budget) survive.
            let base = state.bake_base.clone().unwrap_or_else(|| {
                agent::compose_system_prompt_styled_guarded(
                    &wire.resolver,
                    &wire.profile,
                    wire.prompt_style,
                    wire.eval_guard,
                )
            });
            let prompt = append_active_skills(&base, &state.active);
            let prompt_len = prompt.len();
            let mut warnings = Vec::new();
            if let Some(dir) = &state.session_dir
                && let Err(e) = save_active_skills(dir, &state.active)
            {
                warnings.push(format!(
                    "! skill `{}` active now but will NOT survive resume (persist failed): {e}",
                    r.name
                ));
            }
            // Budget note (spec, known limitation): the token-budget core
            // estimated its base overhead from the prompt at build time;
            // baking a body shifts actual usage by this much. The 10% buffer
            // absorbs typical skill bodies.
            tracing::info!(
                skill = %r.name,
                active = state.active.len(),
                baked_chars = prompt_len,
                "session-scope skill baked into system prompt"
            );
            RouteOutcome::SessionBaked {
                input: input.to_string(),
                prompt,
                skill: r.name.clone(),
                warnings,
            }
        });

        let wire = Arc::clone(self);
        let rebake: SkillRebakeFn = Arc::new(move |bake_base: &str| {
            // Covers both process resume (fresh agent, restored history) and
            // session switches (fresh agent loop): reload the session's active
            // list and re-bake it into the system prompt.
            let mut state = wire.skill.lock().unwrap();
            state.bake_base = Some(bake_base.to_string());
            let dir = state.session_dir.clone()?;
            state.active = load_active_skills(&dir);
            sync_active_set(wire.resolver.active(), &state.active);
            if state.active.is_empty() {
                None
            } else {
                Some(append_active_skills(bake_base, &state.active))
            }
        });

        let resolver = Arc::clone(&self.resolver);
        let summaries = Arc::new(move || resolver.skill_summaries());
        let telemetry = Arc::clone(&self.telemetry);
        let turn_custom = Arc::new(move || {
            // Slash/skill usage snapshot for the turn record; `None` when the
            // turn used no skill (the shell then sets no custom).
            let snap = telemetry.snapshot_and_reset();
            (!snap.as_object().is_none_or(|m| m.is_empty())).then_some(snap)
        });
        let telemetry = Arc::clone(&self.telemetry);
        let session_pointer = self.session_pointer.clone();
        let memory_wire = Arc::clone(self);
        let session_custom = Arc::new(move || {
            // Model-triggered events (recorded during the turn) can't go into
            // turn.custom — clear per-turn state and report the session view.
            telemetry.snapshot_and_reset();
            let mut snap = telemetry.session_snapshot();
            // The fallback chain's degrade ledger rides the same snapshot:
            // it is process-global, so sub-agent hops land here too (they
            // share the parent's provider `Arc`), and this seam is what puts
            // them into `SessionMetrics.custom` in session_metrics.json.
            if let (Some(object), serde_json::Value::Object(fallback)) = (
                snap.as_object_mut(),
                crate::model::fallback::session_snapshot(),
            ) {
                object.extend(fallback);
            }
            // Cell metrics (code road observability) ride the same custom
            // seam: one `cells` object folded from the session's
            // `cell_metrics*.jsonl` — the files on disk are the source of
            // truth, so nothing live crosses the code road.
            if let Some(session_dir) = session_pointer.session_dir()
                && let (Some(object), serde_json::Value::Object(cells)) = (
                    snap.as_object_mut(),
                    crate::shell::cell_stats::session_snapshot(&session_dir),
                )
            {
                object.extend(cells);
            }
            // Memory observability (memory-design-v2 §11): the scenario's
            // shared store counters ride the same custom seam — `/memory`
            // reads the same handles, so the session file gets the totals.
            let memory = memory_wire.memory.lock().unwrap().clone();
            if let (Some(object), Some(scenario)) = (snap.as_object_mut(), memory)
                && let Ok(value) = serde_json::to_value(scenario.metrics_snapshot())
            {
                object.insert("memory".to_string(), value);
            }
            snap
        });

        SkillBridge {
            rebake,
            route,
            summaries,
            turn_custom,
            session_custom,
        }
    }

    /// Per-session boot: the canvas tools + `AskUser` (registered root-only
    /// by the shell — post-build registration never reaches a child's tool
    /// face) and the two queues the run loop services. Re-armed every session
    /// iteration: a `/resume` switch must not carry one session's queues into
    /// the next.
    pub fn session_boot(self: &Arc<Self>) -> SessionBootFn {
        let wire = Arc::clone(self);
        Arc::new(move |session_id: &str, base_dir: &Path| {
            let wire = Arc::clone(&wire);
            let session_id = session_id.to_string();
            let base_dir = base_dir.to_path_buf();
            Box::pin(async move {
                // The command side's window onto this session (`/tools` reads
                // `session_metrics.json` from it) — re-pointed in lockstep
                // with the compactor scope below, once per session iteration.
                wire.session_pointer.set(&session_id, &base_dir);
                // Every session-keyed store (rotation archive, notes, code
                // journal, captures) must serve THIS session: a `/resume`
                // switch re-points the shared scope here, once per session
                // iteration, and the stores resolve their paths at use time
                // (2026-11-04: frozen copies kept writing the abandoned
                // bootstrap session's trees after a switch).
                crate::shell::context_rotation::repoint_current_session(&session_id);
                // Design canvas (M3): per-session canvas server + the three
                // canvas tools. Per-session because the store is
                // `~/.phimint/canvas/<session>/` — a switch must not write one
                // session's screens into another's directory. The launcher is
                // the host's `y` consent gate (1C): `canvas_open` may only
                // ask, and `canvas_push`'s implicit open never launches a
                // browser.
                let (canvas_prompts_tx, canvas_prompts_rx) =
                    mpsc::unbounded_channel::<ApprovalItem>();
                let canvas_host = CanvasHost::with_launch_fn(canvas_prompts_tx, {
                    let opener = Arc::clone(&wire.opener);
                    move |url| opener(url)
                });
                let _ = &canvas_host;
                let canvas_tools = new_canvas_tools(
                    &base_dir,
                    &session_id,
                    Arc::new(ConsentLauncher(canvas_host.clone())),
                );
                // 设计域撤出 (tool-adjustment-design §2.6, B-4, 2026-12-05):
                // the `canvas_*` LLM tools no longer register — the face is
                // withdrawn. The host/kit plumbing below stays bound so the
                // library code keeps its runtime for the plugin-layer return.
                wire.activity.bind(canvas_tools.clone()).await;
                let mut tools: Vec<Arc<dyn Tool>> = Vec::new();
                // `AskUser` — the text half of the design routing: a concept
                // choice answered in a terminal picker instead of on the
                // canvas. Root-only like `canvas_*`. The run loop services the
                // receiver one modal picker at a time. Denied by the tool face
                // (batch runs)? the tool — the model-facing half — never
                // registers, but the queue and the interact-slot arm stay:
                // the slot is also the consent
                // bridge's, and a denied `AskUser` only means the model
                // cannot open the picker itself.
                let (ask_user_tool, ask_rx) = crate::tools::ask_user::new_ask_user_tool();
                wire.interact_slot.arm(ask_user_tool.ask_sender());
                if wire.profile.has("AskUser") {
                    tools.push(ask_user_tool);
                }
                // Row 18 / resume: a session that ever had a canvas comes
                // back closed and reopenable (Ctrl+B) — never auto-relaunched.
                // Sessions with no canvas history show no status at all.
                if base_dir
                    .join("canvas")
                    .join(&session_id)
                    .join("server-info")
                    .exists()
                {
                    canvas_host.note_closed();
                }
                // Session-scope skill bookkeeping: where this session's
                // active list lives (loaded at agent-loop entry).
                {
                    let mut skill = wire.skill.lock().unwrap();
                    skill.session_dir = Some(base_dir.join("sessions").join(&session_id));
                    skill.bake_base = None;
                }
                let shared = Arc::new(Mutex::new(PanelShared::new()));
                *wire.kit.lock().unwrap() = Some(SessionKit {
                    canvas_tools,
                    canvas_host,
                    shared,
                });
                SessionBoot {
                    tools,
                    ask_rx: Some(ask_rx),
                    consent_rx: Some(canvas_prompts_rx),
                }
            })
        })
    }

    /// Per-session teardown (Quit and `/resume` alike): the canvas closes
    /// gracefully first (open tabs land on the farewell page) and only then
    /// stops serving — a bare `shutdown` is exactly the crash shape
    /// `is_failed` reports. The tool-face probe must not keep pointing at a
    /// dead session's canvas while the next one boots.
    pub fn session_end(self: &Arc<Self>) -> SessionEndFn {
        let wire = Arc::clone(self);
        Arc::new(move || {
            let wire = Arc::clone(&wire);
            Box::pin(async move {
                let kit = wire.kit.lock().unwrap().take();
                if let Some(kit) = kit
                    && let Some(canvas) = kit.canvas_tools.canvas().await
                {
                    tracing::info!("tui: session over -> canvas close(SessionEnded) + shutdown");
                    let _ = canvas.close(phi_canvas::CloseReason::SessionEnded).await;
                    canvas.shutdown().await;
                }
                wire.activity.unbind().await;
            })
        })
    }

    /// The panel tick (design §3): canvas subscriptions, lifecycle polls,
    /// click drains, root-turn edges, consent — all product state behind this
    /// one closure; the shell only executes the outcome. Called once per loop
    /// iteration with that tick's facts. T16: the shell honors a synthetic
    /// turn only when no turn is active.
    pub fn tick(self: &Arc<Self>) -> PanelTick {
        let wire = Arc::clone(self);
        Arc::new(move |facts: &TickFacts| {
            let empty = TickOut {
                notes: Vec::new(),
                synthetic: None,
                status: None,
                dirty: false,
            };
            let kit = wire.kit.lock().unwrap().clone();
            let Some(kit) = kit else {
                return empty;
            };
            let host = kit.canvas_host.clone();

            {
                let mut shared = kit.shared.lock().unwrap();
                if facts.turn_fell {
                    shared.turn_fell = true;
                }
                // Lazy live-handle poll: a rebind replaces the handle, and the
                // rest of the cluster reads it next tick. De-duped and
                // throttled; the task swaps the cache and arms the mailbox
                // reset — never the mailbox itself (shell-thread only).
                let now = Instant::now();
                if !shared.check_in_flight && now.duration_since(shared.last_check) >= HANDLE_POLL {
                    shared.check_in_flight = true;
                    shared.last_check = now;
                    let tools = kit.canvas_tools.clone();
                    let shared = kit.shared.clone();
                    tokio::spawn(async move { poll_live_handle(tools, shared).await });
                }
            }

            // 1C lifecycle poll: the phase the status bar reports. The bind is
            // noted before anything acts on its screens, so the host's
            // bookkeeping is reset to the (possibly restored) history the
            // replay below refills — never a mix of two canvases.
            let live = kit.shared.lock().unwrap().live.clone();
            if let Some(canvas) = live.as_ref() {
                if canvas.is_failed() {
                    host.note_failed();
                } else if canvas.close_reason().is_some() {
                    host.note_closed();
                } else {
                    host.note_canvas(&canvas.url(), canvas.port());
                    // An implicit `canvas_push` binds the server without
                    // consulting the launcher (M3) — somebody still has to ask
                    // the user about the browser. Idempotent per URL: an
                    // explicit `canvas_open` already asked.
                    let _ = host.request_model_launch(&canvas.url());
                }
                // Push replay. The broadcast subscription would race the
                // tool's first push (it holds its state lock across `push`),
                // so the host polls the full history — recording is idempotent
                // by seq.
                host.replay_pushes(canvas);
            }

            // Design canvas clicks (M2): queue every event into the mailbox —
            // never injected into an active turn — then drain at the boundary.
            // Idle is ≤ one coalesce window away (M2a). A running turn holds
            // the debt until it settles.
            let mut drain_started = false;
            let mut synthetic = None;
            let mut submitted = None;
            let facts_out;
            {
                let mut shared = kit.shared.lock().unwrap();
                if shared.needs_mailbox_reset {
                    // A rebind rebuilt canvas state from the session store
                    // (seq continues, the last screen comes back), but the
                    // mailbox's per-screen bookkeeping belongs to the old
                    // Canvas and its pending events died with the old
                    // subscription — start it fresh.
                    shared.mailbox = ClickMailbox::new();
                    shared.needs_mailbox_reset = false;
                }
                let mut drained = Vec::new();
                if let Some(rx) = shared.events.as_mut() {
                    while let Ok(event) = rx.try_recv() {
                        drained.push(event);
                    }
                }
                for event in drained {
                    let screen = shared
                        .subscribed
                        .as_ref()
                        .and_then(|canvas| canvas.screen_envelope(event.screen));
                    shared
                        .mailbox
                        .push_event(Instant::now(), &event, screen.as_ref());
                }
                if let Some(text) =
                    shared
                        .mailbox
                        .take_submit(Instant::now(), facts.running, facts.composer_holds)
                {
                    tracing::info!("tui: click mailbox -> user answer");
                    // M2c: a click IS a real user answer — the shell commits
                    // user-turn state at its send site, exactly like the Enter
                    // path. The pick lines are the waiting summary's decided
                    // entries (M2d).
                    drain_started = true;
                    synthetic = Some(Synthetic {
                        text: text.clone(),
                        user: true,
                    });
                    submitted = Some(text);
                }
                facts_out = AnswerFacts {
                    answered: shared.mailbox.answered_screens().into_iter().collect(),
                    pending: shared.mailbox.pending_screens().into_iter().collect(),
                    queued: shared.mailbox.queued_screens().into_iter().collect(),
                    queued_labels: shared.mailbox.queued_labels(),
                };
            }
            // Merged or drained, any pick lines are now sent — they belong in
            // the waiting summary's decided set (host state, outside the lock).
            if let Some(text) = &submitted {
                host.on_answered(&canvas_host::canvas_answer_lines(text));
            }

            // Root-turn falling edge → the waiting screen (1C row 15). The
            // policy lives in canvas_host; this block only executes the push.
            let turn_fell = std::mem::take(&mut kit.shared.lock().unwrap().turn_fell);
            if turn_fell && let Some(envelope) = host.on_root_turn_end(&facts_out, drain_started) {
                // The push is async (it mints a receipt); the bookkeeping
                // is the host's own, and the face follows on the next tick.
                let tools = kit.canvas_tools.clone();
                let host = host.clone();
                let dirty = Arc::clone(&wire.dirty);
                tokio::spawn(async move {
                    if let Some(canvas) = tools.canvas().await
                        && let Ok(receipt) = canvas.push(envelope).await
                    {
                        host.on_push(&receipt);
                        host.on_waiting_push(receipt.screen);
                        dirty.store(true, Ordering::SeqCst);
                    }
                });
            }

            // Consent gate resolution (M3): the user's answer reaches the host
            // here, and the tool's cached launch state follows it so a later
            // `canvas_open` cannot report a stale unanswered wait. A yes that
            // lands after the canvas died recovers like Ctrl+B.
            match host.poll_consent() {
                Some(ConsentOutcome::Decision(decision)) => {
                    let tools = kit.canvas_tools.clone();
                    let dirty = Arc::clone(&wire.dirty);
                    tokio::spawn(async move {
                        tools.set_launch_decision(decision).await;
                        dirty.store(true, Ordering::SeqCst);
                    });
                }
                Some(ConsentOutcome::ReopenAndLaunch) => {
                    let wire = Arc::clone(&wire);
                    let kit = kit.clone();
                    tokio::spawn(async move { wire.reopen_panel(&kit).await });
                }
                None => {}
            }

            // Host notes plus the spawned bits' notes (a failed reopen), all
            // one-shots into the transcript.
            let mut notes = Vec::new();
            while let Some(note) = host.take_note() {
                notes.push(note);
            }
            notes.append(&mut kit.shared.lock().unwrap().notes);

            // Status-bar face (1C row 13). Cheap enough to recompute per tick;
            // only a real change redraws (the shell compares).
            let status = host.status_line(&facts_out);
            let dirty = wire.dirty.swap(false, Ordering::SeqCst);
            TickOut {
                notes,
                synthetic,
                status,
                dirty,
            }
        })
    }

    /// The Enter-boundary rewrite (M2e): pending panel picks merge behind the
    /// typed text as one user message (typed first, blank line, then the pick
    /// lines); the waiting summary is settled here. A `/`-leading submit skips
    /// the merge and keeps the picks queued (M2c slash guard — inside
    /// `take_for_enter`).
    pub fn on_submit(self: &Arc<Self>) -> SubmitHook {
        let wire = Arc::clone(self);
        Arc::new(move |typed: &str| {
            let kit = wire.kit.lock().unwrap().clone()?;
            let merged = {
                let mut shared = kit.shared.lock().unwrap();
                if shared.needs_mailbox_reset {
                    shared.mailbox = ClickMailbox::new();
                    shared.needs_mailbox_reset = false;
                }
                shared.mailbox.take_for_enter(typed)
            };
            let text = merged.unwrap_or_else(|| typed.to_string());
            // Merged or not, any pick lines are now sent — they belong in the
            // waiting summary's decided set.
            kit.canvas_host
                .on_answered(&canvas_host::canvas_answer_lines(&text));
            Some(text)
        })
    }

    /// The panel-reopen key (Ctrl+B, its binding is shell keymap data): the
    /// product rebinds its server — async because a rebind may mint a new URL
    /// — and settles its own consent and notes (a failure note rides the next
    /// tick's `TickOut::notes`). Awaited inline so the redraw sees the result.
    pub fn on_reopen(self: &Arc<Self>) -> ReopenHook {
        let wire = Arc::clone(self);
        Arc::new(move || {
            let wire = Arc::clone(&wire);
            Box::pin(async move {
                let kit = wire.kit.lock().unwrap().clone();
                if let Some(kit) = kit {
                    wire.reopen_panel(&kit).await;
                }
            })
        })
    }

    /// Recover a closed/crashed canvas (1C row 16): rebind a fresh server
    /// (new port ⇒ new URL), note it, and open the browser directly. The
    /// caller's path is already the user's consent — Ctrl+B's own key, or a
    /// `y` that landed after the canvas died. Serialized through the reopen
    /// gate: the key and the consent path can both land here.
    async fn reopen_panel(&self, kit: &SessionKit) {
        let _gate = self.reopen_gate.lock().await;
        match kit.canvas_tools.rebind().await {
            Ok(url) => {
                let canvas = kit.canvas_tools.canvas().await;
                let port = canvas.as_ref().map(|canvas| canvas.port()).unwrap_or(0);
                // Note the URL before granting: a later note for a *different*
                // URL resets consent, and the grant must not be clobbered by
                // the tick.
                kit.canvas_host.note_canvas(&url, port);
                // The bind cleared the host's history — refill it from the
                // store before launching, or the launch target is computed
                // over the cleared list and lands on the root instead of the
                // design.
                if let Some(canvas) = &canvas {
                    kit.canvas_host.replay_pushes(canvas);
                }
                kit.canvas_host.request_user_launch(&url);
                kit.canvas_tools
                    .set_launch_decision(phi_canvas::LaunchDecision::Launched)
                    .await;
                // A rebind is a new Canvas: force the next tick's handle poll
                // so the event subscription follows it immediately.
                let mut shared = kit.shared.lock().unwrap();
                shared.last_check = Instant::now()
                    .checked_sub(HANDLE_POLL)
                    .unwrap_or_else(Instant::now);
            }
            Err(err) => {
                tracing::warn!(error = %err, "canvas reopen failed");
                kit.shared
                    .lock()
                    .unwrap()
                    .notes
                    .push(format!("! Canvas reopen failed: {err}"));
            }
        }
    }
}

/// The async half of the handle poll: ask the tools layer for the live canvas
/// and (re)subscribe whenever the handle is not the one whose events we
/// forward (port 0 ⇒ a rebind is a new Canvas).
async fn poll_live_handle(tools: Arc<phi_canvas::CanvasTools>, shared: Arc<Mutex<PanelShared>>) {
    let live = tools.canvas().await;
    let mut state = shared.lock().unwrap();
    state.check_in_flight = false;
    let needs_sub = match (&live, &state.subscribed) {
        (Some(current), Some(subscribed)) => !Arc::ptr_eq(current, subscribed),
        (Some(_), None) => true,
        (None, _) => false,
    };
    if needs_sub {
        let canvas = live.clone().expect("Some whenever needs_sub");
        let (tx, rx) = mpsc::unbounded_channel();
        let mut sub = canvas.subscribe();
        tokio::spawn(async move {
            loop {
                match sub.recv().await {
                    Ok(event) => {
                        if tx.send(event).is_err() {
                            break; // UI loop gone
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(skipped = n, "canvas click events consumer lagged");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        state.events = Some(rx);
        state.subscribed = live.clone();
        // The mailbox's per-screen bookkeeping belongs to the old Canvas —
        // the tick rebuilds it before draining (shell-thread only).
        state.needs_mailbox_reset = true;
        // PTY harness seam (row 16): kill the first server task without a
        // close to exercise the crash face. One-shot per process — recovery
        // (Ctrl+B) re-subscribes, and a seam re-armed there would kill the
        // recovered canvas again every interval.
        if let Ok(ms) = std::env::var("PHIMINT_CANVAS_CRASH_AFTER_MS")
            && let Ok(ms) = ms.parse::<u64>()
        {
            static CRASH_SEAM_USED: AtomicBool = AtomicBool::new(false);
            if !CRASH_SEAM_USED.swap(true, Ordering::SeqCst) {
                let canvas = live.clone().expect("Some whenever needs_sub");
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    canvas.shutdown().await;
                });
            }
        }
    }
    state.live = live;
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "wire_slots_tests.rs"]
mod slot_tests;

#[cfg(test)]
#[path = "wire_panel_tests.rs"]
mod panel_tests;

#[cfg(test)]
#[path = "wire_canvas_tests.rs"]
mod canvas_tests;
