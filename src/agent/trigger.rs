//! Event-triggered mounting (tool-adjustment-design §3.1): the harness mounts
//! the tools a work event makes necessary — the model never has to remember
//! them. Triggered tools live `Deferred` (off the wire) and open on the event,
//! not by hand; `tool_search` remains the early-opener escape hatch.
//!
//! Mechanism: `ToolActivation` is the mount state (the same one
//! `tool_search` drives), and the pipeline's `after_call` /
//! `after_call_hint` hooks are the event seam — the product table is the
//! tool-face profile (`crate::agent::faces`, trigger rows: 方案 A mounts
//! after a successful call, closed-set lifecycle events mount on
//! `window_rotation` / `lsp_publish`), the kernel never learns which event
//! means what. The mount *lifecycle* below (rotation reset, idle decay,
//! open-handle exemptions — §3.2) is code, not config.

use std::sync::Mutex;

use agent_base::{
    AgentResult, ApprovalRequest, Content, ToolActivation, ToolContext, ToolDecision, ToolPolicy,
};
use async_trait::async_trait;
use serde_json::Value;

use crate::agent::faces::{EventKind, FaceProfile};

/// What this successful call mounts, if anything — the profile's tool rows
/// whose `when` conditions match the call's arguments (boolean equality,
/// missing argument reads `false`; e.g. `Shell` triggers only
/// with `pty: true`, so a plain `grep`/`git` must not drag the task bucket
/// in).
pub fn mounts_for<'a>(profile: &'a FaceProfile, tool_name: &str, args: &Value) -> Vec<&'a str> {
    profile.mounts_for_call(tool_name, args)
}

/// The first-mount hint lines. A silent mount is easy to miss mid-session;
/// one line in the tool result turns it into an explicit notice (design
/// §3.1). Only the write path and the pty path announce — rotation mounting
/// is already explained in the roster.
fn hint_line(_source: &str, newly: &[&str]) -> String {
    if newly.contains(&"task_output") {
        "task_output and task_input are now available for this pty session.".to_string()
    } else {
        format!("mounted: {}", newly.join(", "))
    }
}

/// Mount the rotation bucket. Called at the window-rotation site; every call
/// is idempotent (`activate` reports first-open, nothing else happens).
pub fn mount_on_rotation(profile: &FaceProfile, activation: &ToolActivation) {
    for name in profile.mounts_for_event(EventKind::WindowRotation) {
        activation.activate(name);
    }
}

// ── The async push leg (tool-adjustment-design §3.7 推送层) ────────────
//
// publishDiagnostics is the false-clean rescue: findings that land after the
// edit returned still reach the model. The LSP hook mounts `diagnostics` and
// queues one entry into the coalescing ledger
// (`crate::agent::diagnostics_push`), whose rescue line rides the next tool
// result's hint band (see `after_call_hint` below) or a text-only turn end
// (`PushRescueMiddleware`) — both legs are model-visible and persisted, so
// the notice never ends at the screen.

/// The LSP publish hook: mount what the profile's `lsp_publish` row wires
/// and queue the rescue entry. The line is the push's own explanation (it
/// always rides — the trigger sentence never teaches `lsp_publish`); a face
/// that wires no row gets the notice with no mount, and the notice then
/// stops short of telling the model to run a tool it does not have.
/// `actionable` is honest only while the name is actually on the wire
/// (mounted by this push's row, or still up from an earlier one).
/// Returns the closure code-intel's `LspManager::set_publish_hook` wants;
/// `activation` is the session's one mount ledger.
pub fn diagnostics_publish_hook(
    profile: std::sync::Arc<FaceProfile>,
    activation: ToolActivation,
) -> code_intel::lsp::PublishHook {
    std::sync::Arc::new(move |path: &std::path::Path, count: usize| {
        for name in profile.mounts_for_event(EventKind::LspPublish) {
            activation.activate(name);
        }
        crate::agent::diagnostics_push::push(path, count, activation.is_active("diagnostics"));
    })
}

// ── The exit side (tool-adjustment-design §3.2): rotation reset + idle sweep ─
//
// The mount ledger is sticky on purpose, so the exit side must be deliberate:
// a window rotation resets the face to the initial set (hard boundary), and an
// idle sweep drops tools unused for N turns in between (soft decay). One
// exemption table serves both: an open handle is a promise the face keeps.

/// The idle sweep's patience (tool-adjustment-design §4.3): a mounted tool
/// unused for this many turns drops back to the roster. One constant — see
/// the design for why not to tune it down (a drop costs a prefix rewrite).
pub const IDLE_TURNS: usize = 15;

/// The face-maintenance state: turn clock, per-tool last use (a mount counts
/// as use), and the dirty flag behind the verify exemption. `profile` is the
/// face's declaration — it decides which names a rotation re-mounts; the
/// lifecycle around it (reset / sweep / exemptions) is code.
pub struct FaceState {
    activation: ToolActivation,
    profile: std::sync::Arc<FaceProfile>,
    turns: std::sync::atomic::AtomicUsize,
    /// name -> the turn it was last called on, or first seen mounted.
    seen: Mutex<std::collections::HashMap<String, usize>>,
    /// Writes since the last `verify` — the un-closed-work exemption.
    dirty: std::sync::atomic::AtomicUsize,
    bg: Option<std::sync::Arc<phi_kernel_tools::background_shell::BackgroundTaskRegistry>>,
    children: Mutex<Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>>,
}

impl FaceState {
    pub fn new(
        activation: ToolActivation,
        bg: Option<std::sync::Arc<phi_kernel_tools::background_shell::BackgroundTaskRegistry>>,
        profile: std::sync::Arc<FaceProfile>,
    ) -> Self {
        Self {
            activation,
            profile,
            turns: std::sync::atomic::AtomicUsize::new(0),
            seen: Mutex::new(std::collections::HashMap::new()),
            dirty: std::sync::atomic::AtomicUsize::new(0),
            bg,
            children: Mutex::new(None),
        }
    }

    /// Wire the sub-agent liveness probe (the same busy rule `list_agents`
    /// applies: a `running`/`queued` child is an open handle).
    pub fn set_children_probe(&self, probe: std::sync::Arc<dyn Fn() -> bool + Send + Sync>) {
        *self.children.lock().expect("children probe poisoned") = Some(probe);
    }

    pub fn activation(&self) -> &ToolActivation {
        &self.activation
    }

    /// The face declaration (the panel's MODE column) — `Arc` clone, no lock.
    pub fn profile(&self) -> std::sync::Arc<FaceProfile> {
        std::sync::Arc::clone(&self.profile)
    }

    /// name -> the turn it was last called on, or first seen mounted. A clone:
    /// the caller must not hold the map lock while rendering. NOTE: `note_mounts`
    /// also writes here (a mount counts as use), so a value does not prove a
    /// *call* — `CALLS` from `session_metrics.json` is the real count; this
    /// backs the approximate `LAST USED` column only.
    pub fn seen_snapshot(&self) -> std::collections::HashMap<String, usize> {
        self.seen.lock().expect("seen poisoned").clone()
    }

    /// A process-wide detached face for hosts and tests that never wire a live
    /// one: it carries the default declaration and an empty activation ledger,
    /// so `Direct` tools read `live`, `Deferred` read `dormant`, and MODE
    /// follows `face-default`.
    pub fn detached() -> std::sync::Arc<Self> {
        static DETACHED: std::sync::OnceLock<std::sync::Arc<FaceState>> =
            std::sync::OnceLock::new();
        DETACHED
            .get_or_init(|| {
                std::sync::Arc::new(FaceState::new(
                    phi_agent::ToolActivation::new(),
                    None,
                    FaceProfile::face_default(),
                ))
            })
            .clone()
    }

    pub fn turn(&self) -> usize {
        self.turns.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Advance the turn clock (once per LLM call).
    pub fn bump_turn(&self) {
        self.turns
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// A tool was called (or mounted) — that counts as use (§4.3).
    pub fn note_use(&self, name: &str) {
        self.seen
            .lock()
            .expect("seen poisoned")
            .insert(name.to_string(), self.turn());
    }

    /// First-observed bookkeeping: a mounted tool the ledger has no entry for
    /// gets its clock now — the mount grace (§4.3「挂载即计时」).
    pub fn note_mounts(&self) {
        let now = self.turn();
        let mut seen = self.seen.lock().expect("seen poisoned");
        for name in self.activation.snapshot() {
            seen.entry(name).or_insert(now);
        }
    }

    pub fn mark_write(&self) {
        self.dirty
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn last_seen(&self, name: &str) -> usize {
        self.seen
            .lock()
            .expect("seen poisoned")
            .get(name)
            .copied()
            .unwrap_or_else(|| self.turn())
    }

    /// The open handles the face keeps (§3.2 豁免表): a live pty session, a
    /// running sub-agent, un-verified writes. Both exits consult this.
    pub fn exempt_names(&self) -> std::collections::BTreeSet<String> {
        let mut keep = std::collections::BTreeSet::new();
        if let Some(bg) = &self.bg {
            let pty_live = bg.snapshot_all().iter().any(|s| {
                s.pty
                    && matches!(
                        s.status,
                        phi_kernel_tools::background_shell::BackgroundTaskStatus::Running
                    )
            });
            if pty_live {
                keep.insert("task_output".to_string());
                keep.insert("task_input".to_string());
            }
        }
        let children_probe = self
            .children
            .lock()
            .expect("children probe poisoned")
            .clone();
        match children_probe {
            // No probe (the default multi-agent factory): the face cannot
            // prove the handle is closed, so it errs toward keeping — a
            // missed drop costs one stale schema, a wrong drop strands a
            // running child.
            None => {
                keep.insert("send_message".to_string());
                keep.insert("close_agent".to_string());
                keep.insert("list_agents".to_string());
            }
            Some(probe) => {
                if probe() {
                    keep.insert("send_message".to_string());
                    keep.insert("close_agent".to_string());
                    keep.insert("list_agents".to_string());
                }
            }
        }
        if self.dirty.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            keep.insert("diagnostics".to_string());
        }
        keep
    }

    /// The rotation reset (§3.2, hard boundary): the face returns to its
    /// initial set — open-handle exemptions survive, the look-back bucket
    /// mounts with the rotation itself (whatever the profile's
    /// `window_rotation` row wires), and everything a hand opened drops
    /// back to the roster (reopening is cheap; the call gate says so).
    pub fn on_rotation(&self) {
        // The write-dirty promise spans one boundary: a write in this window
        // keeps diagnostics alive through the next one (the model can still
        // come back for the full picture), then the flag clears and a clean
        // boundary drops it. (verify's old clearing job is gone with the tool.)
        let mut keep = self.exempt_names(); // reads dirty before it clears
        let was_dirty = self.dirty.swap(0, std::sync::atomic::Ordering::Relaxed) > 0;
        if was_dirty {
            keep.insert("diagnostics".to_string());
        }
        for name in self.profile.mounts_for_event(EventKind::WindowRotation) {
            keep.insert(name.to_string());
        }
        self.activation.retain(&keep);
        mount_on_rotation(&self.profile, &self.activation);
    }

    /// The idle sweep (§3.2, soft decay): drop what nothing needed for
    /// [`IDLE_TURNS`], keep the exemptions. Returns the drop count — zero
    /// means the wire did not move (the empty-scan protection falls out).
    pub fn idle_sweep(&self) -> usize {
        let now = self.turn();
        let exempt = self.exempt_names();
        let mut dropped = 0;
        for name in self.activation.snapshot() {
            if exempt.contains(&name) {
                continue;
            }
            if now.saturating_sub(self.last_seen(&name)) >= IDLE_TURNS
                && self.activation.deactivate(&name)
            {
                dropped += 1;
            }
        }
        dropped
    }
}

/// The turn clock + sweep driver (tool-adjustment-design §3.2): once per LLM
/// call it advances the clock, stamps first-seen mounts, and every
/// [`IDLE_TURNS`] turns runs the sweep.
pub struct FaceMaintenance {
    face: std::sync::Arc<FaceState>,
}

impl FaceMaintenance {
    pub fn new(face: std::sync::Arc<FaceState>) -> Self {
        Self { face }
    }
}

#[async_trait::async_trait]
impl agent_base::Middleware for FaceMaintenance {
    async fn on_pre_llm(&self, _ctx: &mut agent_base::PreLlmCtx) -> AgentResult<()> {
        self.face.bump_turn();
        self.face.note_mounts();
        if self.face.turn().is_multiple_of(IDLE_TURNS) {
            self.face.idle_sweep();
        }
        Ok(())
    }
}

/// The trigger half of the product's tool policy: delegates every verdict to
/// the inner policy (consent/audit live there) and mounts trigger buckets on
/// the success path.
pub struct TriggerPolicy {
    inner: Option<std::sync::Arc<dyn ToolPolicy>>,
    activation: ToolActivation,
    /// The face's trigger rows — what a successful call mounts.
    profile: std::sync::Arc<FaceProfile>,
    pending_hint: Mutex<Option<String>>,
    /// The exit-side ledger (§3.2), wired at build: every call is a use, and
    /// writes/verify move the dirty flag.
    face: std::sync::OnceLock<std::sync::Arc<FaceState>>,
}

impl TriggerPolicy {
    /// `inner` may be `None` (tests, auto mode): triggers then work alone and
    /// every call stays auto-approved, exactly like a missing policy.
    pub fn new(
        inner: Option<std::sync::Arc<dyn ToolPolicy>>,
        activation: ToolActivation,
        profile: std::sync::Arc<FaceProfile>,
    ) -> Self {
        Self {
            inner,
            activation,
            profile,
            pending_hint: Mutex::new(None),
            face: std::sync::OnceLock::new(),
        }
    }

    /// Wire the face-maintenance ledger (first setter wins).
    pub fn set_face(&self, face: std::sync::Arc<FaceState>) {
        let _ = self.face.set(face);
    }
}

#[async_trait]
impl ToolPolicy for TriggerPolicy {
    async fn evaluate_approval(&self, tool_name: &str, args: &Value) -> Option<ApprovalRequest> {
        match &self.inner {
            Some(inner) => inner.evaluate_approval(tool_name, args).await,
            None => None,
        }
    }

    fn before_call(
        &self,
        tool_name: &str,
        args: &Value,
        ctx: &ToolContext,
    ) -> AgentResult<ToolDecision> {
        match &self.inner {
            Some(inner) => inner.before_call(tool_name, args, ctx),
            None => Ok(ToolDecision::Proceed),
        }
    }

    fn after_call(
        &self,
        tool_name: &str,
        args: &Value,
        result: &[Content],
        ctx: &ToolContext,
    ) -> AgentResult<()> {
        if let Some(inner) = &self.inner {
            inner.after_call(tool_name, args, result, ctx)?;
        }
        let mounts = mounts_for(&self.profile, tool_name, args);
        let mut newly = Vec::new();
        for name in &mounts {
            if self.activation.activate(name) {
                newly.push(*name);
            }
        }
        if !newly.is_empty() {
            *self.pending_hint.lock().expect("hint lock poisoned") =
                Some(hint_line(tool_name, &newly));
        }
        // Exit-side bookkeeping (§3.2): a call is a use (the mounted ones
        // too), and writes/verify move the dirty flag the exemption reads.
        if let Some(face) = self.face.get() {
            face.note_use(tool_name);
            for name in &mounts {
                face.note_use(name);
            }
            match tool_name {
                "Edit" | "Cell" => face.mark_write(),
                _ => {}
            }
        }
        Ok(())
    }

    /// One-shot hint for the call just made: the first-mount announcement,
    /// and/or the diagnostics-push rescue line (§3.7) — late findings ride
    /// this band into the model's context and the transcript.
    fn after_call_hint(
        &self,
        _tool_name: &str,
        _args: &Value,
        _result: &[Content],
        _ctx: &ToolContext,
    ) -> Option<String> {
        let mount = self.pending_hint.lock().expect("hint lock poisoned").take();
        let rescue = crate::agent::diagnostics_push::take_line();
        match (mount, rescue) {
            (Some(m), Some(r)) => Some(format!("{m}\n{r}")),
            (Some(m), None) => Some(m),
            (None, Some(r)) => Some(r),
            (None, None) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::faces::FaceProfile;
    use serde_json::json;

    fn ctx() -> ToolContext {
        ToolContext::for_test()
    }

    fn policy() -> (TriggerPolicy, ToolActivation) {
        let activation = ToolActivation::new();
        (
            TriggerPolicy::new(None, activation.clone(), FaceProfile::face_default()),
            activation,
        )
    }

    /// A validated custom face — the config-side seam ("加工具 = 改配置").
    fn custom_face(v: serde_json::Value) -> std::sync::Arc<FaceProfile> {
        std::sync::Arc::new(FaceProfile::from_value("t", &v).unwrap())
    }

    /// protects: the write-path leg of the trigger table — a successful edit
    /// mounts the verify bucket and announces it in-band. fails_when: an edit
    /// leaves verify unmounted or silent. why_new=the mechanism is new
    /// (design §3.1). seam=pipeline after_call -> activation; no_claim=that
    /// the model obeys the hint.
    #[tokio::test]
    async fn a_successful_write_mounts_the_diagnostics_bucket_with_a_hint() {
        let (policy, activation) = policy();
        let out = vec![];
        policy
            .after_call(
                "Edit",
                &json!({"path": "a.rs", "mode": "replace"}),
                &out,
                &ctx(),
            )
            .unwrap();
        assert!(
            activation.is_active("diagnostics"),
            "diagnostics must mount"
        );
        let hint = policy
            .after_call_hint("Edit", &json!({}), &out, &ctx())
            .expect("first mount announces itself");
        assert!(hint.contains("diagnostics"), "{hint}");
        // The hint is a one-shot: a second read finds nothing.
        assert!(
            policy
                .after_call_hint("Edit", &json!({}), &out, &ctx())
                .is_none()
        );
    }

    /// protects: the Shell leg only fires on a real pty session —
    /// a plain command must not drag the task bucket in (the negative probe
    /// the design names: grep/git must never mount task_output). fails_when:
    /// a non-pty command mounts the bucket. why_new=the mechanism is new.
    #[tokio::test]
    async fn only_a_pty_command_mounts_the_task_bucket() {
        let (policy, activation) = policy();
        policy
            .after_call("Shell", &json!({"command": "ls"}), &[], &ctx())
            .unwrap();
        assert!(
            !activation.is_active("task_output"),
            "a plain command must not mount the task bucket"
        );
        policy
            .after_call(
                "Shell",
                &json!({"command": "bash", "pty": true}),
                &[],
                &ctx(),
            )
            .unwrap();
        assert!(
            activation.is_active("task_output"),
            "pty mounts task_output"
        );
        assert!(activation.is_active("task_input"), "pty mounts task_input");
    }

    /// protects: an untouched read never mounts anything — the "read-only
    /// session stays clean" probe. fails_when: a read call grows the face.
    #[tokio::test]
    async fn a_read_mounts_nothing() {
        let (policy, activation) = policy();
        for name in ["read_file", "search", "list_files", "repo_map"] {
            policy.after_call(name, &json!({}), &[], &ctx()).unwrap();
        }
        assert!(!activation.is_active("diagnostics"));
        assert!(!activation.is_active("diagnostics"));
    }

    /// protects: the delegation — an inner policy's verdicts survive the
    /// trigger wrapper. fails_when=wrapping silently drops consent/audit
    /// behavior. why_new=the wrapper is new.
    #[tokio::test]
    async fn the_inner_policy_still_decides() {
        struct DenyAll;
        #[async_trait]
        impl ToolPolicy for DenyAll {
            async fn evaluate_approval(
                &self,
                _tool_name: &str,
                _args: &Value,
            ) -> Option<ApprovalRequest> {
                Some(ApprovalRequest {
                    title: "deny".into(),
                    message: "deny".into(),
                    action_key: None,
                    risk_level: agent_base::RiskLevel::Destructive,
                    raw: None,
                    source: None,
                })
            }
        }
        let activation = ToolActivation::new();
        let policy = TriggerPolicy::new(
            Some(std::sync::Arc::new(DenyAll)),
            activation,
            FaceProfile::face_default(),
        );
        let verdict = policy
            .evaluate_approval("Edit", &json!({"mode": "write"}))
            .await;
        assert!(verdict.is_some(), "the inner policy must still speak");
    }

    /// protects: the rotation leg — the bucket mounts on the rotation event
    /// and is idempotent. fails_when=rotation leaves history unmounted.
    #[test]
    fn rotation_mounts_the_lookback_bucket() {
        let activation = ToolActivation::new();
        mount_on_rotation(&FaceProfile::face_default(), &activation);
        assert!(activation.is_active("history"));
        assert!(activation.is_active("notes_read"));
        mount_on_rotation(&FaceProfile::face_default(), &activation);
        assert!(activation.is_active("history"));
    }

    /// protects: the async push leg's delivery (tool-adjustment-design §3.7
    /// 推送层) — late findings ride the next tool result's hint band, the
    /// seam that reaches the model AND the transcript (the old notice-probe
    /// line reached only the screen). fails_when: the model never hears
    /// about findings that landed after the edit returned (the display-only
    /// bug). why_new=the delivery leg is new. seam=push ledger -> hint.
    #[tokio::test]
    async fn late_findings_ride_the_next_tool_result_hint() {
        let _g = crate::agent::diagnostics_push::test_guard();
        crate::agent::diagnostics_push::push(std::path::Path::new("/w/a.rs"), 2, true);
        let (policy, _activation) = policy();
        let out = vec![];
        policy
            .after_call("read_file", &json!({"path": "a.rs"}), &out, &ctx())
            .unwrap();
        let hint = policy
            .after_call_hint("read_file", &json!({}), &out, &ctx())
            .expect("the rescue must reach the hint band");
        assert!(hint.contains("a.rs"), "{hint}");
        assert!(hint.contains("run `diagnostics`"), "{hint}");
    }

    /// protects: the async push leg at the seam level (design §3.7 假干净
    /// 救援) — a non-empty publish mounts the diagnostics bucket and queues
    /// exactly one rescue line for the delivery legs to carry. fails_when=the
    /// push is silent (the false-clean bug returns) or double-fires.
    /// why_new=the leg is new.
    #[test]
    fn a_publish_push_mounts_and_queues_the_rescue() {
        let _g = crate::agent::diagnostics_push::test_guard();
        let activation = ToolActivation::new();
        let hook = diagnostics_publish_hook(FaceProfile::face_default(), activation.clone());
        hook(std::path::Path::new("/w/src/a.rs"), 2);
        assert!(activation.is_active("diagnostics"), "the push must mount");
        let line = crate::agent::diagnostics_push::take_line().expect("the push must be delivered");
        assert!(line.contains("2 problem(s)"), "{line}");
        assert!(line.contains("a.rs"), "{line}");
        assert!(
            line.contains("run `diagnostics`"),
            "diagnostics is on the wire — the rescue may name it: {line}"
        );
        assert!(
            crate::agent::diagnostics_push::take_line().is_none(),
            "one push, one line"
        );
    }

    /// protects: the rotation reset (§3.2 hard boundary) — hand-opened tools
    /// drop back to the roster, open-handle promises survive, and the
    /// look-back bucket mounts with the rotation itself. fails_when=the reset
    /// strands a running handle or keeps a stale opening. why_new=the exit
    /// side is new. seam=compactor Reset -> face.
    #[test]
    fn the_rotation_reset_keeps_promises_and_drops_the_rest() {
        let activation = ToolActivation::new();
        let face = FaceState::new(activation.clone(), None, FaceProfile::face_default());
        face.set_children_probe(std::sync::Arc::new(|| false));
        activation.activate("view_image"); // a hand opening
        activation.activate("diagnostics"); // dirty writes keep it
        activation.activate("send_message"); // a closed child handle
        face.mark_write();
        face.on_rotation();
        assert!(
            !activation.is_active("view_image"),
            "hand openings drop at the boundary"
        );
        assert!(
            activation.is_active("diagnostics"),
            "dirty work is a promise the face keeps"
        );
        assert!(
            !activation.is_active("send_message"),
            "a closed child handle drops"
        );
        assert!(
            activation.is_active("history"),
            "the look-back bucket mounts with the rotation itself"
        );
        assert!(activation.is_active("notes_read"));
        // The write-dirty promise spans exactly one boundary.
        face.on_rotation();
        assert!(
            !activation.is_active("diagnostics"),
            "a clean boundary drops it"
        );
    }

    /// protects: the idle sweep (§3.2 soft decay) — a tool nothing needed for
    /// [`IDLE_TURNS`] drops; a used one survives (the mount grace covers the
    /// fresh); an empty scan moves nothing. fails_when=the sweep eats live
    /// work or churns the wire pointlessly. why_new=the soft decay is new.
    #[test]
    fn the_idle_sweep_drops_the_stale_and_keeps_the_live() {
        let activation = ToolActivation::new();
        let face = FaceState::new(activation.clone(), None, FaceProfile::face_default());
        face.set_children_probe(std::sync::Arc::new(|| false));
        activation.activate("view_image");
        activation.activate("current_model");
        face.note_mounts(); // both clock in at the mount turn
        assert_eq!(face.idle_sweep(), 0, "fresh mounts carry the grace");
        for _ in 0..IDLE_TURNS {
            face.bump_turn();
            face.note_use("current_model");
        }
        assert_eq!(face.idle_sweep(), 1, "exactly the stale one drops");
        assert!(!activation.is_active("view_image"), "the stale one is gone");
        assert!(activation.is_active("current_model"), "the used one stays");
        assert_eq!(face.idle_sweep(), 0, "an empty scan moves nothing");
    }

    /// Value: protects=config-side mounting ("加工具 = 改配置") — a `when`
    /// row mounts only on a boolean-equality match, every declared
    /// condition together. fails_when=the match loosens to "any" or a
    /// missing argument reads true. why_new=the profile drives the table
    /// now (tool-face-profiles-design). seam=after_call -> activation.
    #[tokio::test]
    async fn a_when_row_mounts_only_on_a_boolean_match() {
        let face = custom_face(json!({
            "name": "t",
            "tools": {"resident": ["Shell"], "deferred": [],
                      "triggered": ["task_output", "task_input"]},
            "triggers": [{"tool": "Shell", "when": {"pty": true},
                          "mount": ["task_output", "task_input"]}]
        }));
        let activation = ToolActivation::new();
        let policy = TriggerPolicy::new(None, activation.clone(), face);
        policy
            .after_call("Shell", &json!({"command": "ls"}), &[], &ctx())
            .unwrap();
        assert!(
            !activation.is_active("task_output"),
            "a plain command must not mount the task bucket"
        );
        policy
            .after_call(
                "Shell",
                &json!({"command": "bash", "pty": true}),
                &[],
                &ctx(),
            )
            .unwrap();
        assert!(
            activation.is_active("task_output"),
            "pty mounts task_output"
        );
        assert!(activation.is_active("task_input"), "pty mounts task_input");
    }

    /// Value: protects=闭集事件接线 (config wires the events code emits) —
    /// the rotation and publish legs mount exactly what the profile's rows
    /// name, and a face without an `lsp_publish` row still gets the push
    /// notice (push 自带说明行) but no mount. fails_when=the code hardcodes
    /// a mount the profile does not declare. why_new=the profile drives the
    /// table now. seam=event -> activation.
    #[test]
    fn lifecycle_events_mount_what_the_profile_wires() {
        let _g = crate::agent::diagnostics_push::test_guard();
        let face = custom_face(json!({
            "name": "t",
            "tools": {"resident": [], "deferred": [],
                      "triggered": ["history", "diagnostics"]},
            "triggers": [
                {"tool": "diagnostics", "mount": ["history", "diagnostics"]},
                {"on": "window_rotation", "mount": ["history"]}
            ]
        }));
        let activation = ToolActivation::new();
        mount_on_rotation(&face, &activation);
        assert!(activation.is_active("history"), "the row mounts");
        assert!(
            !activation.is_active("diagnostics"),
            "rotation mounts only what its row names"
        );

        // No `lsp_publish` row on this face: the push still carries its own
        // explanation line but mounts nothing.
        let hook = diagnostics_publish_hook(face, activation.clone());
        hook(std::path::Path::new("/w/src/a.rs"), 1);
        assert!(
            !activation.is_active("diagnostics"),
            "a face that never wires lsp_publish never mounts on it"
        );
        let line = crate::agent::diagnostics_push::take_line()
            .expect("the push still carries its own line");
        assert!(
            !line.contains("run `diagnostics`"),
            "the instruction names a tool this face cannot call here: {line}"
        );
    }
}
