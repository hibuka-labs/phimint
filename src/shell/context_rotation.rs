//! Context rotation — the application shell.
//!
//! The decision state machine lives in `agent_works::rotation_policy`
//! ([`TokenBudgetCore`]: phases, base overhead, message assembly). This
//! module is the thin [`ContextCompaction`] shell around it that owns the
//! phimint-specific I/O:
//!
//! - **Archive**: on [`TokenBudgetAction::Reset`], write the outgoing
//!   window to history.
//! - **Thread hint**: read the model's own handoff note and seed the
//!   fresh window with it.
//! - **Mechanical handoff**: extract activity ledger from outgoing window.
//! - **TUI notification**: a global handle exposes the reset count so the
//!   UI loop can announce window rotations.
//!
//! agent-base stays strategy-free: it calls [`ContextCompaction::compact`]
//! every Continue point and validates the output against the sendability
//! contract; this shell (via the core) supplies the strategy.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;

use phi_agent::{
    ChatMessage, CompactionKind, CompactionOutcome, ContextCompaction, HintSlot, SessionId,
    TokenBudgetAction, TokenBudgetCore, estimate_messages_tokens, persist_window_messages,
};

use phi_kernel_tools::context_rotation::{
    HistoryStore, NotesStore, SessionScope, build_handoff_block, extract_artifact_index_liveness,
    extract_ledger, extract_plan_state, extract_result_digest, hinted_plan_objective,
    read_thread_hint, snapshot_thread_hint,
};

/// Note names shown on the hint slot's one-line notes index (see
/// [`TokenBudgetCompactor::notes_index_line`]).
const NOTES_INDEX_MAX: usize = 8;

/// Global handle to the token-budget compactor for TUI access.
/// Set during agent build; the TUI checks `reset_count()` after each turn
/// to display a window-rotation notification.
static TOKEN_BUDGET_COMPACTOR: std::sync::Mutex<Option<Arc<TokenBudgetCompactor>>> =
    std::sync::Mutex::new(None);

/// Get the current window reset count from the global compactor.
/// Returns 0 if token-budget is not enabled.
pub fn window_reset_count() -> usize {
    TOKEN_BUDGET_COMPACTOR
        .lock()
        .ok()
        .and_then(|c| c.as_ref().map(|c| c.reset_count()))
        .unwrap_or(0)
}

/// Whether the futility brake has paused window rotation (work budget too
/// small to hold one turn of work). Returns false if token-budget is not
/// enabled.
pub fn futility_braked() -> bool {
    TOKEN_BUDGET_COMPACTOR
        .lock()
        .ok()
        .and_then(|c| c.as_ref().map(|c| c.core().braked()))
        .unwrap_or(false)
}

/// Store the compactor handle globally (called during agent build).
///
/// This mutates process-global state: in production there is exactly one
/// agent per process, so the last install wins and is the only one. Tests
/// build agents in parallel, so a test that installs a compactor and a test
/// that reads the global must serialize on
/// `global_compactor_test_lock` — otherwise the reader sees the writer's
/// compactor (a different reset count) and fails at random.
pub fn set_global_compactor(compactor: Arc<TokenBudgetCompactor>) {
    if let Ok(mut guard) = TOKEN_BUDGET_COMPACTOR.lock() {
        *guard = Some(compactor);
    }
}

/// Re-point every session-keyed store to a resumed session — the `/resume`
/// switch. Called from `Wire::session_boot`, the one per-session seam the
/// shell re-arms every session iteration. The compactor carries the shared
/// [`SessionScope`] that the history/notes stores and the code-cell factory
/// also hold (build.rs hands out one handle), so a single re-point here moves
/// them all; the rotation counter is reseeded from the target's archive
/// alongside. No compactor installed (token budget off) means no
/// session-keyed stores exist — nothing to do.
pub fn repoint_current_session(session_id: &str) {
    let compactor = TOKEN_BUDGET_COMPACTOR
        .lock()
        .ok()
        .and_then(|guard| guard.clone());
    match compactor {
        Some(compactor) => compactor.repoint(session_id),
        None => tracing::debug!(
            "repoint_current_session: no token-budget compactor installed, nothing to re-point"
        ),
    }
}

/// Test-only lock serializing every test that installs or observes the
/// process-global compactor handle.
///
/// A tokio mutex, because one of the two holders is an async test and a
/// `std` guard must not be held across an await. The sync holder takes it
/// with `blocking_lock`; the async holder awaits it.
#[cfg(test)]
pub(crate) fn global_compactor_test_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    &LOCK
}

/// Startup notice when the requested budget was clamped to the viability
/// floor (v4 A-side: tell the user the true minimum instead of silently
/// swallowing the value). Set during agent build; run.rs drains it into
/// the transcript.
static CLAMP_NOTICE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn set_clamp_notice(notice: String) {
    if let Ok(mut guard) = CLAMP_NOTICE.lock() {
        *guard = Some(notice);
    }
}

/// Take the clamp notice (None afterwards), if token-budget is not enabled
/// or no clamp happened, returns None.
pub fn take_clamp_notice() -> Option<String> {
    CLAMP_NOTICE.lock().ok().and_then(|mut g| g.take())
}

/// One rotation's observability record (§15-S6): which handoff source fed
/// the fresh window (hit-rate numerator), how big the near band came out,
/// and two re-read baselines. `reread_of_near_band` is the needle — reads in
/// this window whose path rode the **previous near band** (the verbatim 32K
/// §15.2 wants driven to zero). `reread_of_prev_window` is the contrast —
/// the same reads counted against the **whole** previous window, so the
/// near-band win is told apart from the cross-window remainder (§13-P3-2:
/// "治 79%" is not the near band's alone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RotationMetrics {
    pub from_window: usize,
    pub to_window: usize,
    /// `model_notes` / `mechanical_floor` / `none`.
    pub handoff_source: String,
    pub near_messages: usize,
    pub near_tokens: usize,
    pub reread_of_near_band: usize,
    pub reread_of_prev_window: usize,
}

/// The `read_file` paths in a message slice, in order — the raw signal the
/// two re-read baselines compare against.
fn read_paths(messages: &[ChatMessage]) -> Vec<String> {
    let mut out = Vec::new();
    for msg in messages {
        if let ChatMessage::Assistant {
            tool_calls: Some(calls),
            ..
        } = msg
        {
            for call in calls {
                if call.name == "read_file"
                    && let Ok(args) = serde_json::from_str::<serde_json::Value>(&call.arguments)
                    && let Some(path) = args.get("path").and_then(|p| p.as_str())
                {
                    out.push(path.to_string());
                }
            }
        }
    }
    out
}

/// Application shell around [`TokenBudgetCore`] (see module docs).
pub struct TokenBudgetCompactor {
    core: TokenBudgetCore,
    /// The live session's storage scope — history, notes and the session dir
    /// resolve their paths through it at use time, so one re-point (the
    /// `/resume` switch) moves every subsequent write. A frozen session id
    /// kept writing the abandoned bootstrap session's trees after a switch
    /// (2026-11-04) — the misrouting this scope exists to prevent.
    scope: Arc<SessionScope>,
    /// Agent name (used for notes path and thread hint lookup).
    agent_name: String,
    /// Number of window resets that have occurred (TUI notification).
    reset_count: AtomicUsize,
    /// Event mount for the trigger bucket (tool-adjustment-design §3.1/§3.2):
    /// a rotation resets the face to its initial set (open handles survive)
    /// and mounts the look-back bucket. Set at build; a compactor without one
    /// (tests) simply leaves the face alone.
    rotation_face: std::sync::OnceLock<std::sync::Arc<crate::agent::trigger::FaceState>>,
    /// Which recovery verbs this agent's face can cash (review F6/F10, B9):
    /// item `[id N]` anchors need `history`/`notes_read`, artifact anchors
    /// need `code_cell` (`obs.fetch` is its Python API). Injected by the app
    /// — the kernel never consults a product-side mount list. Unset = the
    /// main face (FULL): look-back mounts at rotation, `code_cell` resident.
    anchor_caps: std::sync::OnceLock<phi_kernel_tools::context_rotation::AnchorCaps>,
    /// The last rotation's metrics (§15-S6) — take them with
    /// [`TokenBudgetCompactor::take_metrics`].
    last_metrics: std::sync::Mutex<Option<RotationMetrics>>,
    /// Read paths the previous near band carried — the `reread_of_near_band`
    /// baseline (the 32K the model was handed verbatim).
    near_band_paths: std::sync::Mutex<Vec<String>>,
    /// Read paths anywhere in the previous window — the `reread_of_prev_window`
    /// contrast baseline (near band plus the archived remainder).
    prev_window_paths: std::sync::Mutex<Vec<String>>,
}

impl TokenBudgetCompactor {
    pub fn new(core: TokenBudgetCore, scope: Arc<SessionScope>, agent_name: String) -> Self {
        let this = Self {
            core,
            scope,
            agent_name,
            reset_count: AtomicUsize::new(0),
            rotation_face: std::sync::OnceLock::new(),
            anchor_caps: std::sync::OnceLock::new(),
            last_metrics: std::sync::Mutex::new(None),
            near_band_paths: std::sync::Mutex::new(Vec::new()),
            prev_window_paths: std::sync::Mutex::new(Vec::new()),
        };
        // Seed the rotation counter from the target's archive: a resumed
        // session may already hold windows 001..N, and a counter restarting
        // at 1 would truncate `windows/001.jsonl` on the next rotation.
        this.reseed_window_id();
        this
    }

    /// Wire the face-maintenance ledger (tool-adjustment-design §3.2). Called
    /// at build, once — the first setter wins and a second call is ignored.
    pub fn set_rotation_face(&self, face: std::sync::Arc<crate::agent::trigger::FaceState>) {
        let _ = self.rotation_face.set(face);
    }

    /// Inject the face's anchor-cashing verbs (B9). Called at build, once —
    /// a carved face (e.g. a child without `code_cell`) passes its reduced
    /// set so anchors never point at tools the face cannot call.
    pub fn set_anchor_caps(&self, caps: phi_kernel_tools::context_rotation::AnchorCaps) {
        let _ = self.anchor_caps.set(caps);
    }

    /// Take the last rotation's metrics (None before the first reset).
    pub fn take_metrics(&self) -> Option<RotationMetrics> {
        self.last_metrics.lock().expect("metrics poisoned").take()
    }

    /// The effective caps: injected set, or FULL for the main face.
    fn anchor_caps(&self) -> phi_kernel_tools::context_rotation::AnchorCaps {
        self.anchor_caps
            .get()
            .copied()
            .unwrap_or(phi_kernel_tools::context_rotation::AnchorCaps::FULL)
    }

    /// Serve a different session — the `/resume` switch. Every store sharing
    /// this compactor's scope follows; the rotation counter is reseeded from
    /// the target's archive so numbering continues instead of clobbering.
    pub fn repoint(&self, session_id: &str) {
        self.scope.repoint(session_id);
        self.reseed_window_id();
    }

    /// Continue the current session's archive numbering: the next rotation
    /// archives as `last_window_id + 1` (filenames on disk are the authority
    /// — see [`HistoryStore::last_window_id`]).
    fn reseed_window_id(&self) {
        let next = HistoryStore::new_scoped(Arc::clone(&self.scope)).last_window_id() + 1;
        self.core.state().window_id.store(next, Ordering::Relaxed);
    }

    /// The decision core (window id, base overhead, config access).
    pub fn core(&self) -> &TokenBudgetCore {
        &self.core
    }

    /// Number of window resets that have occurred.
    pub fn reset_count(&self) -> usize {
        self.reset_count.load(Ordering::Relaxed)
    }

    /// One-line index of the notes directory for the hint slot: the fresh
    /// window knows what exists without spending tool calls listing it
    /// (session 20261103_4206f951: every window paid list/read calls to
    /// rediscover the same files). One line, capped — the slot is attention,
    /// not a directory dump.
    fn notes_index_line(&self) -> Option<String> {
        let notes = NotesStore::new_scoped(Arc::clone(&self.scope), &self.agent_name);
        let mut files = notes.list_files(None, NOTES_INDEX_MAX + 1);
        if files.is_empty() {
            return None;
        }
        let more = files.len() > NOTES_INDEX_MAX;
        files.truncate(NOTES_INDEX_MAX);
        let mut names: Vec<String> = files
            .iter()
            .map(|f| {
                if f.chars().count() > 48 {
                    let head: String = f.chars().take(48).collect();
                    format!("{head}…")
                } else {
                    f.clone()
                }
            })
            .collect();
        if more {
            names.push("+more".to_string());
        }
        // B4: a notes path anchor promises no point-in-time content — a
        // read returns the file as it is NOW. Say so once, on the line.
        Some(format!(
            "notes/: {} (reads show current content)",
            names.join(", ")
        ))
    }

    /// Append a nudge at the END, right after the latest tool result —
    /// that is where the model's attention is. Prepending buries the nudge
    /// at position 0, thousands of tokens before the work in progress, and
    /// the model ignores it (session 20260908_2ecc530a: 14 fallbacks sent,
    /// 0 handoffs written). Prior messages pass through untouched.
    fn append_nudge(
        messages: &[ChatMessage],
        nudge: ChatMessage,
        kind: CompactionKind,
    ) -> CompactionOutcome {
        let mut result = Vec::with_capacity(messages.len() + 1);
        result.extend_from_slice(messages);
        result.push(nudge);
        CompactionOutcome {
            kind,
            messages: result,
        }
    }
}

#[async_trait]
impl ContextCompaction for TokenBudgetCompactor {
    async fn compact(
        &self,
        _session_id: &SessionId,
        messages: &[ChatMessage],
    ) -> Option<CompactionOutcome> {
        let total_tokens = estimate_messages_tokens(messages);
        match self.core.evaluate(total_tokens) {
            TokenBudgetAction::None => None,

            TokenBudgetAction::Reminder(msg) => {
                Some(Self::append_nudge(messages, msg, CompactionKind::Reminder))
            }
            TokenBudgetAction::Fallback(msg) => {
                Some(Self::append_nudge(messages, msg, CompactionKind::Fallback))
            }

            TokenBudgetAction::Reset {
                previous_window,
                new_window,
            } => {
                // A rotation is the look-back moment AND the face's hard
                // boundary (tool-adjustment-design §3.2): reset the mounted
                // face to its initial set — open handles survive, everything
                // a hand opened drops back to the roster — and open the
                // history/notes_read bucket with the rotation itself.
                if let Some(face) = self.rotation_face.get() {
                    face.on_rotation();
                }
                // 1. Archive the outgoing window (best effort — a failed
                //    archive is logged and the rotation proceeds; the data
                //    is lost from history but the session stays healthy).
                let store = HistoryStore::new_scoped(Arc::clone(&self.scope));
                let archived_ok = if let Err(e) = store.archive_window(previous_window, messages) {
                    tracing::warn!(
                        session_id = %self.scope.session_id(),
                        window_id = previous_window,
                        error = %e,
                        "failed to archive window messages"
                    );
                    false
                } else {
                    tracing::info!(
                        session_id = %self.scope.session_id(),
                        window_id = previous_window,
                        message_count = messages.len(),
                        "archived window messages to history"
                    );
                    // `messages.jsonl` is NOT deleted here. It used to be, to
                    // stop a resume re-injecting the already-archived window —
                    // but that left the session with no restorable snapshot at
                    // all: unlisted by the picker and blank on resume whenever
                    // the process died before the next turn-end persist (and
                    // both rotated sessions did, on the same tool panic).
                    // Instead the file is rewritten below with just the fresh
                    // window, which is both non-reinjecting AND restorable.
                    true
                };

                // 2. The handoff carrier: `notes/thread_hint.md` — the
                //    fixed-section file `write_handoff` renders (free text
                //    via `notes_write` is the explicit degraded path). The
                //    block is built below, after the plan is known: its
                //    `Objective:` follows plan.objective first (review F4).
                let thread_hint_text = read_thread_hint(
                    self.scope.base_dir(),
                    &self.scope.session_id(),
                    &self.agent_name,
                );
                // §3.8/§11-14: the rolling handoff gets snapshotted per
                // archived window — human/audit only, no model-facing read
                // interface. Best effort: a failed snapshot is logged, the
                // rotation proceeds.
                if let Some(text) = &thread_hint_text
                    && let Err(e) = snapshot_thread_hint(
                        self.scope.base_dir(),
                        &self.scope.session_id(),
                        &self.agent_name,
                        previous_window,
                        text,
                    )
                {
                    tracing::warn!(error = %e, "failed to snapshot thread hint");
                }

                // 2b. Mechanical activity ledger (v4): extracted from the
                //    outgoing window with zero model participation — the
                //    fallback nudge is advisory, this is the guarantee
                //    (session 20260909_e7053736: 9/9 nudges ignored, 10/10
                //    windows re-read the same files). Mirrored into notes
                //    so `notes_list_files` is never empty at the minimum
                //    budget. Best effort on both I/O.
                let notes = NotesStore::new_scoped(Arc::clone(&self.scope), &self.agent_name);
                let ledger = extract_ledger(messages, previous_window, self.anchor_caps().history);
                if let Some(text) = &ledger
                    && let Err(e) = notes.write_file("activity_ledger.md", text)
                {
                    tracing::warn!(error = %e, "failed to mirror activity ledger to notes");
                }
                // 2b-2. Plan state (privileged channel): the live
                //    `update_plan` objective+steps, verbatim and uncapped —
                //    the display-only protocol forgets everything at a
                //    rotation while the task is still on its checklist.
                //    Mirrored to notes/plan_state.md; a window that made no
                //    plan call reads the mirror back, so the plan survives
                //    rotation until the model actually changes it.
                let extracted_plan = extract_plan_state(messages);
                let plan = extracted_plan.clone().or_else(|| {
                    notes
                        .read_file("plan_state.md", None, None)
                        .ok()
                        .filter(|text| !text.trim().is_empty())
                });
                if let Some(text) = &extracted_plan
                    && let Err(e) = notes.write_file("plan_state.md", text)
                {
                    tracing::warn!(error = %e, "failed to mirror plan state to notes");
                }
                // 2a. The structured handoff block (§3.6/§5 pipeline): parse
                //     the carrier, resolve `[ref:…]` backward from the last
                //     `write_handoff` call (ref semantics: as of the call),
                //     fall back to the plan floor. Its presence still drives
                //     the seed variant in the core. Anchors respect the
                //     face's cashing verbs (B9): no look-back tool → no
                //     `[id N]`, never a dead pointer.
                let plan_objective = plan.as_deref().and_then(hinted_plan_objective);
                let handoff = build_handoff_block(
                    messages,
                    thread_hint_text.as_deref(),
                    plan_objective.as_deref(),
                    previous_window,
                    self.anchor_caps(),
                );
                // 2c. Mechanical artifact index (M3c): what the outgoing
                //    window spilled to the artifact store. The bodies travel
                //    with the archive but stay fetchable (`obs.fetch('<id>')`)
                //    — the index is their part in the fresh window.
                // B5: a capture id whose body is gone from the artifact
                // store is a dead pointer — drop the entry. Bodies live in
                // `captures/` beside the journal (the store layout of
                // code_road::code_artifacts_dir).
                let artifacts_dir = self.scope.session_dir().join("captures");
                let artifact_index =
                    extract_artifact_index_liveness(messages, self.anchor_caps(), &|id| {
                        artifacts_dir.join(id).exists()
                    });
                // 2c-2. Result digest (the content layer): bounded excerpts
                //     of the outgoing window's read/command results. AFTER
                //     archive_window (E1 — the recovery pointer needs the
                //     archive's outcome and the real window id), and cut at
                //     the near band's boundary: the band already carries the
                //     tail verbatim (one copy of a result, never two).
                let band_cap = phi_agent::band_cap(
                    self.core.config().context_window_tokens,
                    self.core.config().near_keep_divisor,
                    self.core.config().work_budget,
                );
                // The band itself, computed once: the digest cuts at its
                // boundary and the S6 metrics below measure it. Measuring
                // `messages[band_start..]` would count rows the band skipped
                // and image pixels it dropped — an inflated number that can
                // read past the 1/n cap (S2 regression: the metric must equal
                // what actually rides).
                let near = phi_agent::collect_near_band(messages, band_cap);
                let band_start = phi_agent::band_start(messages, band_cap);
                let result_digest = extract_result_digest(
                    messages,
                    previous_window,
                    archived_ok,
                    band_start,
                    self.anchor_caps(),
                );
                // 2c-3. Rotation metrics (§15-S6): handoff hit-rate source,
                //     near-band size, and the two re-read baselines — the
                //     needle (`reread_of_near_band`: this window's reads that
                //     rode the previous near band) and its contrast
                //     (`reread_of_prev_window`: the same reads against the
                //     whole previous window, so the near-band win is not
                //     confused with the cross-window remainder, F8).
                let handoff_source = handoff
                    .as_deref()
                    .and_then(|b| b.split("source=").nth(1))
                    .and_then(|r| r.split(' ').next())
                    .unwrap_or("none")
                    .to_string();
                let near_messages = near.len();
                let near_tokens = estimate_messages_tokens(&near);
                let near_paths = read_paths(&near);
                let window_paths = read_paths(messages);
                let reread_of_near_band = {
                    let prev = self
                        .near_band_paths
                        .lock()
                        .expect("near band paths poisoned");
                    window_paths.iter().filter(|p| prev.contains(p)).count()
                };
                let reread_of_prev_window = {
                    let prev = self
                        .prev_window_paths
                        .lock()
                        .expect("prev window paths poisoned");
                    window_paths.iter().filter(|p| prev.contains(p)).count()
                };
                *self
                    .near_band_paths
                    .lock()
                    .expect("near band paths poisoned") = near_paths;
                *self
                    .prev_window_paths
                    .lock()
                    .expect("prev window paths poisoned") = window_paths;
                let metrics = RotationMetrics {
                    from_window: previous_window,
                    to_window: new_window,
                    handoff_source,
                    near_messages,
                    near_tokens,
                    reread_of_near_band,
                    reread_of_prev_window,
                };
                tracing::info!(
                    target: "rotation_metrics",
                    from_window = metrics.from_window,
                    to_window = metrics.to_window,
                    handoff_source = metrics.handoff_source,
                    near_messages = metrics.near_messages,
                    near_tokens = metrics.near_tokens,
                    reread_of_near_band = metrics.reread_of_near_band,
                    reread_of_prev_window = metrics.reread_of_prev_window,
                    "window rotation metrics"
                );
                *self.last_metrics.lock().expect("metrics poisoned") = Some(metrics);

                // 2d. Notes index: computed AFTER the mirrors above, so the
                //    line reflects what the notes directory holds now. Slot
                //    order (handoff, plan, notes index, artifact index,
                //    ledger — the ledger LAST, freshest, closest to the seed
                //    where attention is) is core policy.
                let notes_index = self.notes_index_line();
                let hint = HintSlot {
                    handoff,
                    plan,
                    notes_index,
                    artifact_index,
                    result_digest,
                    ledger,
                };

                // 3. Assemble + commit the fresh window.
                let new_messages = self
                    .core
                    .build_reset_messages(messages, hint, previous_window);
                let new_window = self.core.commit_reset();
                self.reset_count.fetch_add(1, Ordering::Relaxed);

                // 3b. Persist the fresh window immediately. `messages.jsonl`
                //     must always hold *something* restorable: the turn-end
                //     persist is the only other writer, and a rotation is
                //     usually followed by more work in this turn — dying in
                //     between (a tool panic, a crash) used to leave the
                //     session invisible to the resume picker.
                let session_dir = self.scope.session_dir();
                if let Err(e) = std::fs::create_dir_all(&session_dir) {
                    tracing::warn!(error = %e, "failed to create session dir for fresh window");
                }
                if let Err(e) = persist_window_messages(&session_dir, &new_messages) {
                    tracing::warn!(error = %e, "failed to persist fresh window after reset");
                }

                tracing::info!(
                    session_id = %self.scope.session_id(),
                    from_window = previous_window,
                    to_window = new_window,
                    new_message_count = new_messages.len(),
                    "window reset complete"
                );
                Some(CompactionOutcome {
                    kind: CompactionKind::Reset,
                    messages: new_messages,
                })
            }
        }
    }

    fn token_count_hint(&self, _session_id: &SessionId) -> Option<usize> {
        // We don't have access to messages here; fall back to the react loop's
        // own estimation. Return None so it uses ContextWindowManager.
        None
    }
}
#[cfg(test)]
#[path = "context_rotation_tests.rs"]
mod tests;
