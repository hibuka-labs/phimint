//! Event-triggered mounting (tool-adjustment-design §3.1): the harness mounts
//! the tools a work event makes necessary — the model never has to remember
//! them. Triggered tools live `Deferred` (off the wire) and open on the event,
//! not by hand; `ToolSearch` remains the early-opener escape hatch.
//!
//! Mechanism: `ToolActivation` is the mount state (the same one
//! `ToolSearch` drives), and the pipeline's `after_call` /
//! `after_call_hint` hooks are the event seam — the product table is the
//! tool-face profile (`crate::agent::faces`, trigger rows: 方案 A mounts
//! after a successful call, closed-set lifecycle events mount on
//! `window_rotation`), the kernel never learns which event means what. The
//! mount *lifecycle* below (additive rotation mount; mounts never drop — the
//! idle sweep stays an explicit opt-in, not wired into `FaceMaintenance`,
//! because the tools array heads the provider's cached prefix).

use std::sync::Mutex;

use agent_base::{
    AgentResult, ApprovalRequest, Content, ToolActivation, ToolContext, ToolDecision, ToolPolicy,
};
use async_trait::async_trait;
use serde_json::Value;

use crate::agent::faces::{Bucket, EventKind, FaceProfile};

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
/// §3.1). Rotation mounting is already explained in the roster.
fn hint_line(_source: &str, newly: &[&str]) -> String {
    format!("mounted: {}", newly.join(", "))
}

/// Mount the rotation bucket. Called at the window-rotation site; every call
/// is idempotent (`activate` reports first-open, nothing else happens).
pub fn mount_on_rotation(profile: &FaceProfile, activation: &ToolActivation) {
    for name in profile.mounts_for_event(EventKind::WindowRotation) {
        activation.activate(name);
    }
}

// ── The async push leg ─────────────────────────────────────────────────
//
// Language-server findings that land after the edit returned reach the model
// without any tool on the face: the LSP publish hook feeds the hidden ledger
// (`crate::agent::diagnostics_push`), whose notice rides the next tool
// result's hint band (see `after_call_hint` below), a text-only turn end, or
// the next request's system context. No mount state participates.

// ── Mount lifecycle: bounded attention, cache-safe eviction ───────────────
//
// The tools array is the head of the provider's cached prefix: adding or
// removing a tool invalidates the system prompt and the whole conversation
// after it. Mounting is therefore sticky between events, and every drop rides
// an event that already changes the tools array:
//
// - `ToolSearch` opening a new deferred tool over [`MAX_OPEN_DEFERRED`]
//   evicts the least-recently-used opened deferred tool in the same turn —
//   the wire changes once, so the eviction costs no extra cache miss and the
//   mounted set stays bounded (attention/token hygiene).
// - window rotation prunes tools unused during the previous window (plus
//   open-handle exemptions), then mounts the look-back bucket (History/Notes).
//   The rotation already rewrites history, so the pruning costs no extra
//   cache miss and only what is still in use survives.
// - a standalone idle sweep is NOT wired into `FaceMaintenance`: dropping a
//   tool on its own re-bills the whole conversation when the model reopens it.
//   `FaceState::idle_sweep` remains an explicit opt-in knob.

/// The idle sweep's patience (tool-adjustment-design §4.3): a mounted tool
/// unused for this many turns drops back to the roster. Only an explicit
/// `FaceState::idle_sweep` call acts on it; the default `FaceMaintenance`
/// middleware never sweeps (prompt-cache discipline).
pub const IDLE_TURNS: usize = 15;

/// Cap on opened `Deferred` tools (attention/token hygiene): when a mount
/// pushes the count past this bound, the least-recently-used opened deferred
/// tool is evicted in the same turn (one tools-array change, no extra cache
/// miss). Open-handle exemptions (`Agent` with a live handle) are never
/// evicted, so the set may exceed the cap while handles are open.
pub const MAX_OPEN_DEFERRED: usize = 4;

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
    /// Turn at which the current context window started (updated on rotation);
    /// rotation pruning drops mounted tools whose last seen turn is older.
    window_start: std::sync::atomic::AtomicUsize,
    /// Cap on opened deferred tools; see [`MAX_OPEN_DEFERRED`].
    max_open_deferred: std::sync::atomic::AtomicUsize,
    children: Mutex<Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>>,
}

impl FaceState {
    pub fn new(activation: ToolActivation, profile: std::sync::Arc<FaceProfile>) -> Self {
        Self {
            activation,
            profile,
            turns: std::sync::atomic::AtomicUsize::new(0),
            seen: Mutex::new(std::collections::HashMap::new()),
            window_start: std::sync::atomic::AtomicUsize::new(0),
            max_open_deferred: std::sync::atomic::AtomicUsize::new(MAX_OPEN_DEFERRED),
            children: Mutex::new(None),
        }
    }

    /// Override the opened-deferred cap (tests; a host may tune it).
    pub fn set_max_open_deferred(&self, cap: usize) {
        self.max_open_deferred
            .store(cap, std::sync::atomic::Ordering::Relaxed);
    }

    /// Last-seen turn of a mounted tool, `0` when the ledger has no entry
    /// (never called nor stamped) — rotation pruning treats that as stale.
    fn seen_turn_or_zero(&self, name: &str) -> usize {
        self.seen
            .lock()
            .expect("seen poisoned")
            .get(name)
            .copied()
            .unwrap_or(0)
    }

    /// Wire the sub-agent liveness probe (the same busy rule `ListAgents`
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

    fn last_seen(&self, name: &str) -> usize {
        self.seen
            .lock()
            .expect("seen poisoned")
            .get(name)
            .copied()
            .unwrap_or_else(|| self.turn())
    }

    /// The open handles the face keeps (§3.2 豁免表): a running sub-agent,
    /// un-verified writes. Both exits consult this.
    pub fn exempt_names(&self) -> std::collections::BTreeSet<String> {
        let mut keep = std::collections::BTreeSet::new();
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
                keep.insert("Agent".to_string());
            }
            Some(probe) => {
                if probe() {
                    keep.insert("Agent".to_string());
                }
            }
        }
        keep
    }

    /// The rotation hook: prune tools unused during the previous window,
    /// mount the profile's `window_rotation` bucket, and enforce the open cap.
    ///
    /// Rotation already rewrites the conversation history (the provider cache
    /// is cold either way), so pruning here costs no extra cache miss. Tools
    /// used in the window that just closed and open-handle exemptions survive;
    /// everything else drops back to the roster.
    pub fn on_rotation(&self) {
        let now = self.turn();
        let window_start = self
            .window_start
            .swap(now, std::sync::atomic::Ordering::Relaxed);
        let exempt = self.exempt_names();
        let stale: Vec<String> = self
            .activation
            .snapshot()
            .into_iter()
            .filter(|name| !exempt.contains(name))
            .filter(|name| self.seen_turn_or_zero(name) < window_start)
            .collect();
        for name in stale {
            self.activation.deactivate(&name);
        }
        mount_on_rotation(&self.profile, &self.activation);
        self.enforce_open_cap();
    }

    /// Bound the opened `Deferred` set to `max_open_deferred`.
    ///
    /// Runs in the same turn as a mount (or a rotation), so the tools array
    /// changes once. Evicts the least-recently-used opened deferred tools
    /// (older `seen` turn first; wire/open order breaks ties) until the count
    /// fits, skipping open-handle exemptions. Survivors keep their wire order:
    /// `deactivate` removes without reordering.
    pub fn enforce_open_cap(&self) -> usize {
        let exempt = self.exempt_names();
        let cap = self
            .max_open_deferred
            .load(std::sync::atomic::Ordering::Relaxed);
        let opened = self.activation.snapshot();
        let mut deferred: Vec<(usize, usize, String)> = opened
            .iter()
            .enumerate()
            .filter(|(_, name)| self.profile.bucket(name) == Some(Bucket::Deferred))
            .filter(|(_, name)| !exempt.contains(*name))
            .map(|(order, name)| (self.last_seen(name), order, name.clone()))
            .collect();
        if deferred.len() <= cap {
            return 0;
        }
        deferred.sort_by_key(|(seen, order, _)| (*seen, *order));
        let evict = deferred.len() - cap;
        let mut dropped = 0;
        for (_, _, name) in deferred.into_iter().take(evict) {
            if self.activation.deactivate(&name) {
                dropped += 1;
                tracing::info!(
                    tool = %name,
                    cap,
                    "open deferred tool evicted (LRU; same-turn mount, no extra cache miss)"
                );
            }
        }
        dropped
    }

    /// The idle sweep (§3.2, soft decay): drop what nothing needed for
    /// [`IDLE_TURNS`], keep the exemptions. Returns the drop count — zero
    /// means the wire did not move (the empty-scan protection falls out).
    /// Explicit opt-in only: `FaceMaintenance` does not call this.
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

/// The turn clock: once per LLM call it advances the clock and stamps
/// first-seen mounts. It does NOT drop idle tools — mounting is sticky for the
/// session (see the module section on the mount lifecycle); `idle_sweep`
/// stays available only as an explicit opt-in call.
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
        // too).
        if let Some(face) = self.face.get() {
            face.note_use(tool_name);
            for name in &mounts {
                face.note_use(name);
            }
            // Stamp newly activated mounts (a `ToolSearch` call opens tools
            // inside the tool, before this hook runs) and enforce the open
            // cap in the same turn as the mount: the tools array changes
            // once, so the eviction adds no extra cache miss.
            face.note_mounts();
            face.enforce_open_cap();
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
        let rescue = crate::agent::diagnostics_push::take_line("hint-band");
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
    use agent_base::Middleware;
    use serde_json::json;
    use std::sync::Arc;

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

    /// protects: an edit grows no tool on the face — code checks are a
    /// hidden push layer now, never a mounted tool and never a hint line.
    /// fails_when: Edit mounts something or announces a tool.
    #[tokio::test]
    async fn an_edit_mounts_nothing_on_the_default_face() {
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
        assert!(!activation.is_active("History"));
        assert!(!activation.is_active("Notes"));
        assert!(
            policy
                .after_call_hint("Edit", &json!({}), &out, &ctx())
                .is_none(),
            "no mount announcement and no pending code check"
        );
    }

    /// protects: the Shell leg only fires on a matching `when` — a plain
    /// command must not drag a conditional bucket in (the negative probe the
    /// design names: grep/git must never mount it). fails_when: a non-matching
    /// command mounts the bucket. why_new=the mechanism is new. Pinned on a
    /// custom face (the shipped face wires no Shell rows anymore).
    #[tokio::test]
    async fn only_a_matching_command_mounts_the_conditional_bucket() {
        let face = custom_face(json!({
            "name": "t",
            "tools": {"resident": ["Shell"], "deferred": [],
                      "triggered": ["History", "Notes"]},
            "triggers": [
                {"tool": "Shell", "when": {"pty": true}, "mount": ["History"]},
                {"tool": "Shell", "when": {"background": true}, "mount": ["Notes"]}
            ]
        }));
        let activation = ToolActivation::new();
        let policy = TriggerPolicy::new(None, activation.clone(), face.clone());
        policy
            .after_call("Shell", &json!({"command": "ls"}), &[], &ctx())
            .unwrap();
        assert!(
            !activation.is_active("History") && !activation.is_active("Notes"),
            "a plain command must not mount the conditional buckets"
        );
        policy
            .after_call(
                "Shell",
                &json!({"command": "bash", "pty": true}),
                &[],
                &ctx(),
            )
            .unwrap();
        assert!(activation.is_active("History"), "pty matches its row");
        assert!(
            !activation.is_active("Notes"),
            "pty does not match the other row"
        );
        let activation = ToolActivation::new();
        let policy = TriggerPolicy::new(None, activation.clone(), face.clone());
        policy
            .after_call(
                "Shell",
                &json!({"command": "sleep 1", "background": true}),
                &[],
                &ctx(),
            )
            .unwrap();
        assert!(activation.is_active("Notes"), "background matches its row");
        assert!(
            !activation.is_active("History"),
            "background does not match the other row"
        );
    }

    /// protects: an untouched read never mounts anything — the "read-only
    /// session stays clean" probe. fails_when: a read call grows the face.
    #[tokio::test]
    async fn a_read_mounts_nothing() {
        let (policy, activation) = policy();
        for name in ["Read", "Read", "ListFiles", "RepoMap"] {
            policy.after_call(name, &json!({}), &[], &ctx()).unwrap();
        }
        assert!(!activation.is_active("History"));
        assert!(!activation.is_active("Notes"));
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
        assert!(activation.is_active("History"));
        assert!(activation.is_active("Notes"));
        mount_on_rotation(&FaceProfile::face_default(), &activation);
        assert!(activation.is_active("History"));
    }

    /// protects: the hidden push leg's delivery — late findings ride the
    /// next tool result's hint band with their actual rows, never naming a
    /// tool or a language server. fails_when: the model never hears about
    /// findings that landed after the edit returned.
    #[tokio::test]
    async fn late_findings_ride_the_next_tool_result_hint() {
        let _g = crate::agent::diagnostics_push::test_guard();
        crate::agent::diagnostics_push::publish(
            std::path::Path::new("/w/a.rs"),
            &[code_intel::lsp::DiagnosticEntry {
                severity: code_intel::lsp::Severity::Error,
                line: 3,
                column: 5,
                message: "unresolved name".into(),
                code: Some("E0425".into()),
            }],
            std::path::Path::new("/w"),
        );
        let (policy, _activation) = policy();
        let out = vec![];
        policy
            .after_call("Read", &json!({"path": "a.rs"}), &out, &ctx())
            .unwrap();
        let hint = policy
            .after_call_hint("Read", &json!({}), &out, &ctx())
            .expect("the notice must reach the hint band");
        assert!(hint.contains("Code check: 1 error(s)"), "{hint}");
        assert!(hint.contains("a.rs:3:5  E0425  unresolved name"), "{hint}");
        assert!(
            !hint.contains("Diagnostics") && !hint.contains("LSP"),
            "{hint}"
        );
    }

    /// protects: the rotation hook is additive — the look-back bucket mounts
    /// with the rotation itself, and every already-mounted tool survives. A
    /// rotation rewrites the conversation history anyway; dropping a hand
    /// opening here would additionally move the tools array and lose the
    /// static tools+system prefix (prompt-cache discipline). fails_when=
    /// rotation drops an open tool or leaves the bucket unmounted.
    #[test]
    fn rotation_mounts_the_lookback_bucket_without_dropping_openings() {
        let activation = ToolActivation::new();
        let face = FaceState::new(activation.clone(), FaceProfile::face_default());
        face.set_children_probe(std::sync::Arc::new(|| false));
        activation.activate("ViewImage"); // a hand opening
        activation.activate("Agent"); // a closed child handle
        face.on_rotation();
        assert!(
            activation.is_active("ViewImage"),
            "hand openings stay mounted across rotation"
        );
        assert!(
            activation.is_active("Agent"),
            "already-mounted tools stay mounted across rotation"
        );
        assert!(
            activation.is_active("History"),
            "the look-back bucket mounts with the rotation itself"
        );
        assert!(activation.is_active("Notes"));
    }

    /// Value: protects=prompt-cache stability of the wire tools list — the
    /// default face-maintenance middleware advances the clock and stamps
    /// mounts but never drops an idle tool. fails_when=the old idle sweep is
    /// re-wired into `on_pre_llm`, changing the tools array mid-session.
    #[tokio::test]
    async fn face_maintenance_never_drops_a_mounted_tool() {
        let activation = ToolActivation::new();
        let face = Arc::new(FaceState::new(
            activation.clone(),
            FaceProfile::face_default(),
        ));
        face.set_children_probe(Arc::new(|| false));
        activation.activate("ViewImage");
        let mw = FaceMaintenance::new(Arc::clone(&face));
        let mut ctx = agent_base::PreLlmCtx {
            session_id: agent_base::SessionId::new(1),
            messages: vec![],
            tools: vec![],
            emit_fn: None,
            turn_count: 1,
            max_turns: 10,
        };
        for _ in 0..(IDLE_TURNS * 3) {
            mw.on_pre_llm(&mut ctx).await.unwrap();
        }
        assert!(
            activation.is_active("ViewImage"),
            "default maintenance must leave the tools array untouched"
        );
        assert_eq!(face.turn(), IDLE_TURNS * 3, "the turn clock still advances");
    }

    /// protects: the explicit idle sweep remains a working knob for a host
    /// that opts into paying a prefix rewrite — a tool nothing needed for
    /// [`IDLE_TURNS`] drops; a used one survives; an empty scan moves nothing.
    #[test]
    fn the_idle_sweep_drops_the_stale_and_keeps_the_live() {
        let activation = ToolActivation::new();
        let face = FaceState::new(activation.clone(), FaceProfile::face_default());
        face.set_children_probe(std::sync::Arc::new(|| false));
        activation.activate("ViewImage");
        activation.activate("WebFetch");
        face.note_mounts(); // both clock in at the mount turn
        assert_eq!(face.idle_sweep(), 0, "fresh mounts carry the grace");
        for _ in 0..IDLE_TURNS {
            face.bump_turn();
            face.note_use("WebFetch");
        }
        assert_eq!(face.idle_sweep(), 1, "exactly the stale one drops");
        assert!(!activation.is_active("ViewImage"), "the stale one is gone");
        assert!(activation.is_active("WebFetch"), "the used one stays");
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
                      "triggered": ["History"]},
            "triggers": [{"tool": "Shell", "when": {"pty": true},
                          "mount": ["History"]}]
        }));
        let activation = ToolActivation::new();
        let policy = TriggerPolicy::new(None, activation.clone(), face);
        policy
            .after_call("Shell", &json!({"command": "ls"}), &[], &ctx())
            .unwrap();
        assert!(
            !activation.is_active("History"),
            "a plain command must not mount the bucket"
        );
        policy
            .after_call(
                "Shell",
                &json!({"command": "bash", "pty": true}),
                &[],
                &ctx(),
            )
            .unwrap();
        assert!(activation.is_active("History"), "pty matches the when row");
    }

    /// Value: protects=闭集事件接线 (config wires the events code emits) —
    /// the rotation mounts exactly what the profile's row names, nothing
    /// more. fails_when=the code hardcodes a mount the profile does not
    /// declare. seam=event -> activation.
    #[test]
    fn lifecycle_events_mount_what_the_profile_wires() {
        let face = custom_face(json!({
            "name": "t",
            "tools": {"resident": [], "deferred": [],
                      "triggered": ["History"]},
            "triggers": [{"on": "window_rotation", "mount": ["History"]}]
        }));
        let activation = ToolActivation::new();
        mount_on_rotation(&face, &activation);
        assert!(activation.is_active("History"), "the row mounts");
        assert!(
            !activation.is_active("Notes"),
            "rotation mounts only what its row names"
        );
    }

    /// Value: protects=bounded attention/token load without extra cache
    /// misses — rotation prunes tools that were unused during the window
    /// that just closed, keeps the ones still in use, and still mounts the
    /// look-back bucket. fails_when=rotation keeps stale mounted tools forever
    /// or drops a tool the window actually used.
    #[test]
    fn rotation_prunes_only_tools_unused_in_the_previous_window() {
        let activation = ToolActivation::new();
        let face = FaceState::new(activation.clone(), FaceProfile::face_default());
        face.set_children_probe(Arc::new(|| false));
        activation.activate("ViewImage");
        activation.activate("WebFetch");
        face.note_mounts(); // both stamped at turn 0 (mount grace)
        for _ in 0..3 {
            face.bump_turn();
        }
        face.note_use("ViewImage"); // used in window 1
        face.on_rotation(); // first boundary: both were seen in window 1
        assert!(activation.is_active("ViewImage"));
        assert!(activation.is_active("WebFetch"));

        for _ in 0..2 {
            face.bump_turn();
        }
        face.note_use("ViewImage"); // used again in window 2; WebFetch never
        face.on_rotation();
        assert!(
            activation.is_active("ViewImage"),
            "used this window survives"
        );
        assert!(
            !activation.is_active("WebFetch"),
            "unused all previous window drops at the boundary"
        );
        assert!(activation.is_active("History") && activation.is_active("Notes"));
    }

    /// Value: protects=the attention cap — opening deferred tools past the
    /// cap evicts the least-recently-used one in the same turn (same tools
    /// array change, no extra cache miss) and keeps wire order of survivors.
    /// fails_when=the mounted set grows without bound or evicts the hot tool.
    #[test]
    fn open_cap_evicts_the_least_recently_used_deferred_tool() {
        let activation = ToolActivation::new();
        let face = FaceState::new(activation.clone(), FaceProfile::face_default());
        face.set_children_probe(Arc::new(|| false));
        face.set_max_open_deferred(2);
        activation.activate("ViewImage");
        activation.activate("WebFetch");
        face.note_mounts();
        face.bump_turn();
        face.note_use("ViewImage"); // ViewImage is hot, WebFetch is stale
        activation.activate("Memory"); // pushes over the cap
        assert_eq!(face.enforce_open_cap(), 1, "exactly one eviction");
        assert!(!activation.is_active("WebFetch"), "LRU evicted");
        assert!(activation.is_active("ViewImage"));
        assert!(activation.is_active("Memory"));
        assert_eq!(
            activation.snapshot(),
            vec!["ViewImage".to_string(), "Memory".to_string()],
            "survivors keep their wire order"
        );
    }

    /// Value: protects=open-handle exemptions — a live sub-agent (or
    /// background task) is never evicted by the cap, even when that leaves
    /// the non-exempt count at the bound. fails_when=eviction strands a
    /// running handle.
    #[test]
    fn open_cap_never_evicts_an_open_handle() {
        let activation = ToolActivation::new();
        let face = FaceState::new(activation.clone(), FaceProfile::face_default());
        face.set_children_probe(Arc::new(|| true)); // a child is running
        face.set_max_open_deferred(1);
        activation.activate("Agent");
        activation.activate("Skill");
        activation.activate("UpdatePlan");
        face.note_mounts();
        let dropped = face.enforce_open_cap();
        assert_eq!(dropped, 1, "one non-exempt tool drops to fit the cap");
        assert!(activation.is_active("Agent"), "open handle survives");
        assert!(!activation.is_active("Skill"), "oldest non-exempt drops");
        assert!(activation.is_active("UpdatePlan"));
    }
}
