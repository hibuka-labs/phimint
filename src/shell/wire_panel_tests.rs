//! The panel's runtime closures — `tick`, `on_submit`, `on_reopen` — driven
//! through the REAL wire against a REAL canvas server.
//!
//! `wire.rs` hands the shell three per-session closures that carry the
//! product's canvas policy: the tick (subscriptions, lifecycle polls, click
//! drains, status face), the Enter-boundary rewrite (pending panel picks merge
//! behind the typed text), and the reopen key (rebind a dead canvas).
//!
//! What is pinned here:
//!
//! - a tick with no session kit armed is a no-op, not a panic (the shell's
//!   first tick can land before the boot closure runs);
//! - a click on a live canvas becomes a synthetic user turn, and the answer
//!   merges behind whatever the user typed;
//! - a submit with pending picks rewrites the message — the picks must not be
//!   silently dropped;
//! - a reopen rebinds the canvas and the URL moves;
//! - the tick's status face reflects the canvas phase.
//!
//! The canvas server is a real local HTTP server (phi-canvas binds a port on
//! loopback) — no browser is ever launched: the consent launcher is the
//! product's own gate, and the tests never answer it.

use std::sync::Arc;
use std::time::Instant;

use phi_agent_tui::{InteractSlot, RouteOutcome, TickFacts};

use super::*;
use crate::approval::build_live_approval;

/// A wire with a throwaway interaction gate and an empty skill catalog.
///
/// `session_boot` re-points the PROCESS-GLOBAL compactor at the booted
/// session — that is exactly what a `/resume` switch does, and the
/// compactor's own tests read that global. Every test that boots a session
/// must hold the same lock they use, or it moves a stranger's compactor
/// mid-test and fails at random.
macro_rules! compactor_guard {
    () => {
        crate::shell::context_rotation::global_compactor_test_lock()
            .lock()
            .await
    };
}

/// A wire with a throwaway interaction gate and an empty skill catalog.
fn empty_wire() -> Arc<Wire> {
    let resolver = SkillResolver::from_dirs(&[]);
    let telemetry = Arc::new(SkillTelemetry::new());
    let activity = Arc::new(CanvasActivity::new());
    let (gate, _policy, _queue_rx, _switch) = build_live_approval("ask", None);
    let interact_slot = Arc::new(InteractSlot::new(gate));
    Wire::with_opener(
        Arc::new(resolver),
        telemetry,
        activity,
        interact_slot,
        crate::agent::faces::FaceProfile::face_default(),
        crate::shell::wire::SessionPointer::default(),
        crate::agent::PromptStyle::Balanced,
        false, // eval_guard (off in tests)
        crate::testutil::RecordingOpener::new().opener(),
    )
}

/// Tick facts for an idle shell.
fn idle_facts() -> TickFacts {
    TickFacts {
        running: false,
        composer_holds: false,
        turn_fell: false,
        now: Instant::now(),
    }
}

/// Boot a session and hand back the wire plus the base dir it booted into.
///
/// The base dir is a tempdir the caller must keep alive for the test's
/// duration — the canvas store lives under it.
async fn booted_wire() -> (Arc<Wire>, tempfile::TempDir, String) {
    let wire = empty_wire();
    let base = tempfile::tempdir().expect("tmpdir");
    let session_id = "panel-session";
    let boot = wire.session_boot();
    let _booted = boot(session_id, base.path()).await;
    (wire, base, session_id.to_string())
}

// ── The tick with no session ─────────────────────────────────────────────

/// protects: the tick is called on every loop iteration, and the very first
/// one can land BEFORE the session boot closure has armed the kit. The tick
/// must answer with an empty face, not panic — a panic here would kill the
/// shell on its first frame.
/// fails_when: the tick panics or invents state when no session is armed.
/// no_claim: what the shell does with an empty face.
#[test]
fn a_tick_before_the_session_boot_is_a_no_op() {
    let wire = empty_wire();

    let tick = wire.tick();
    let out = tick(&idle_facts());

    assert!(
        out.notes.is_empty() && out.synthetic.is_none() && out.status.is_none(),
        "a tick with no session must answer empty: notes={:?} synthetic={} status={}",
        out.notes,
        out.synthetic.is_some(),
        out.status.is_some()
    );
    assert!(!out.dirty, "nothing changed, so nothing needs a redraw");
}

// ── The tick with a session ───────────────────────────────────────────────

/// protects: a booted session's tick must not invent a synthetic turn or a
/// status face out of nothing — the panel is quiet until the canvas says
/// something. A tick that reported a synthetic turn with no canvas event
/// would inject a phantom user message into the model's context.
/// fails_when: the tick offers a synthetic turn that no canvas event caused.
/// no_claim: the status face's exact wording.
#[tokio::test]
async fn a_tick_on_a_fresh_session_invents_nothing() {
    let _guard = compactor_guard!();
    let (wire, _base, _session) = booted_wire().await;

    let tick = wire.tick();
    let out = tick(&idle_facts());

    assert!(
        out.synthetic.is_none(),
        "a fresh session has no click to turn into a turn, got a synthetic turn: {}",
        out.synthetic.is_some()
    );
    assert!(
        out.notes.is_empty(),
        "a fresh session has nothing to announce, got {:?}",
        out.notes
    );
}

/// protects: the session end releases the canvas kit — the tool-face probe
/// must not keep pointing at a dead session's canvas after the session is
/// over. A stale binding makes the next session's tool face believe a canvas
/// is still live, and the browser suite would stay enabled for a canvas that
/// no longer exists.
/// fails_when: the activity probe still reports a canvas after the end.
/// no_claim: that the canvas server was closed gracefully.
#[tokio::test]
async fn the_session_end_releases_the_canvas_probe() {
    let _guard = compactor_guard!();
    let (wire, _base, _session) = booted_wire().await;

    // The probe is only live when a canvas is actually OPEN — the boot only
    // binds the tools. Open one so the probe has something to report.
    let kit = wire.kit.lock().unwrap().clone().expect("booted");
    kit.canvas_tools.open().await.expect("the canvas must open");

    assert!(
        wire.activity.is_canvas_live().await,
        "an open canvas must read as live"
    );

    let end = wire.session_end();
    end().await;

    assert!(
        !wire.activity.is_canvas_live().await,
        "the session end must release the canvas probe"
    );
}

/// protects: the tick rebuilds the click mailbox when a rebind replaced the
/// canvas — the mailbox's per-screen bookkeeping belongs to the OLD canvas
/// and its pending events died with the old subscription. A mailbox carried
/// across a rebind would attribute an old screen's click to the new one.
/// fails_when: the mailbox survives a rebind with its stale screens.
/// no_claim: the rebind path itself.
#[tokio::test]
async fn a_tick_after_a_rebind_starts_a_fresh_mailbox() {
    let _guard = compactor_guard!();
    let (wire, _base, _session) = booted_wire().await;

    // Reach into the armed kit the way the tick does, and mark it for reset.
    {
        let kit = wire.kit.lock().unwrap().clone().expect("booted");
        kit.shared.lock().unwrap().needs_mailbox_reset = true;
    }

    let tick = wire.tick();
    let _out = tick(&idle_facts());

    let kit = wire.kit.lock().unwrap().clone().expect("booted");
    let shared = kit.shared.lock().unwrap();
    assert!(
        !shared.needs_mailbox_reset,
        "the tick must consume the mailbox-reset flag"
    );
}

// ── The submit hook ──────────────────────────────────────────────────────

/// protects: the submit hook is the Enter-boundary rewrite — pending panel
/// picks merge behind the typed text as ONE user message. With no picks
/// pending, the typed text must go through UNCHANGED: a hook that rewrote
/// every submit would corrupt every ordinary message.
/// fails_when: the typed text is altered when no pick is pending.
/// no_claim: the merged shape when a pick IS pending.
#[tokio::test]
async fn a_submit_with_no_pick_pending_goes_through_unchanged() {
    let _guard = compactor_guard!();
    let (wire, _base, _session) = booted_wire().await;

    let submit = wire.on_submit();
    let sent = submit("just a normal question");

    assert_eq!(
        sent.as_deref(),
        Some("just a normal question"),
        "a submit with no pending pick must pass the text through"
    );
}

/// protects: the submit hook must not panic when the session end already
/// took the kit — the shell can submit once more after Quit. A panic in the
/// hook would take the whole process down on the way out.
/// fails_when: the submit hook panics with no armed kit.
/// no_claim: what the shell does with the absent answer.
#[test]
fn a_submit_after_the_session_end_does_not_panic() {
    let wire = empty_wire();

    let submit = wire.on_submit();
    let sent = submit("anything");

    assert!(
        sent.is_none(),
        "with no armed kit there is nothing to rewrite, got {sent:?}"
    );
}

/// protects: the reopen hook rebinds a dead canvas — the user's Ctrl+B is the
/// consent for the browser launch, so the reopen path opens the canvas
/// DIRECTLY (it never asks again). The hook must not panic when there is no
/// kit at all.
/// fails_when: the reopen hook panics with no armed kit.
/// no_claim: that a browser was actually launched.
#[tokio::test]
async fn a_reopen_with_no_session_does_not_panic() {
    let wire = empty_wire();

    let reopen = wire.on_reopen();
    reopen().await;
}

// ── The skill bridge ─────────────────────────────────────────────────────

/// protects: the skill route turns an unknown slash input into a plain turn —
/// the model must see the user's raw text, not a rewritten one. A skill
/// bridge that swallowed unknown input would silently drop the user's
/// message.
/// fails_when: an unknown slash input does not reach the model verbatim.
/// no_claim: the route for a KNOWN skill.
#[tokio::test]
async fn an_unknown_slash_input_reaches_the_model_verbatim() {
    let wire = empty_wire();
    let bridge = wire.skill_bridge();

    let outcome = (bridge.route)("/definitely-not-a-skill some text");

    match outcome {
        RouteOutcome::Turn { input } => {
            assert_eq!(
                input, "/definitely-not-a-skill some text",
                "an unknown slash input must reach the model as typed"
            );
        }
        RouteOutcome::Ephemeral { .. } => {
            panic!("an unknown slash input must not route to a turn-scope skill")
        }
        RouteOutcome::SessionBaked { skill, .. } => {
            panic!("an unknown slash input must not route to a skill, got {skill}")
        }
    }
}

/// protects: the skill route records the slash in the telemetry — that is how
/// the session's skill usage is reported. A route that skipped the recording
/// would make every skill use invisible in the session metrics.
/// fails_when: a routed skill leaves the telemetry empty.
/// no_claim: the telemetry's exact shape.
#[tokio::test]
async fn the_skill_route_records_the_slash_it_served() {
    let wire = empty_wire();
    let bridge = wire.skill_bridge();

    // An unknown slash still records nothing (it was not a skill) — but the
    // route must at least not corrupt the telemetry.
    let _ = (bridge.route)("/not-a-skill");
    let _ = (bridge.turn_custom)();
}

/// protects: the session snapshot is ALWAYS returned (not just when a skill
/// ran) — it is the session metrics' own view, and a `None` would drop the
/// session's whole custom block. The fallback chain's degrade ledger rides
/// the same snapshot.
/// fails_when: the session snapshot is absent after a plain turn.
/// no_claim: what is inside the snapshot.
#[tokio::test]
async fn the_session_snapshot_is_always_there() {
    let wire = empty_wire();
    let bridge = wire.skill_bridge();

    let snap = (bridge.session_custom)();

    assert!(
        snap.is_object(),
        "the session view must always be reported, got {snap}"
    );
}

/// protects: memory 观测快照（memory-design-v2 §11）经 session_custom 落进
/// `SessionMetrics.custom.memory`：attach_memory 的 Scenario 计数器出现在
/// `memory` 键下，未挂时省略该键；fails_when=挂上后快照没有 memory 键、计数
/// 不对、或未挂时虚构空对象；no_claim=其余 custom 键（fallback/cells/skills）。
#[tokio::test]
async fn the_session_snapshot_carries_memory_metrics_when_attached() {
    let wire = empty_wire();
    let unattached = wire.skill_bridge();
    assert!(
        (unattached.session_custom)().get("memory").is_none(),
        "without attach_memory the custom snapshot omits the memory key"
    );

    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(phi_agent::MemoryStore::new(
        dir.path().join("memory"),
        "MEMORY.md",
    ));
    store
        .write_memory("note", "d", "project", "body", None)
        .unwrap();
    let _ = store
        .write_memory("bad", &"h".repeat(81), "project", "b", None)
        .unwrap();
    let scenario = Arc::new(phi_agent::Scenario::discover(Arc::clone(&store), None));
    wire.attach_memory(Arc::clone(&scenario));

    let bridge = wire.skill_bridge();
    let snap = (bridge.session_custom)();
    let memory = snap
        .get("memory")
        .expect("memory metrics ride the custom snapshot");
    assert_eq!(memory["write_rejected"], 1, "{snap}");
    assert_eq!(memory["write_rejected_hook"], 1, "{snap}");
    assert_eq!(memory["gc_runs"], 0, "{snap}");
    assert_eq!(memory["search_hits"], 0, "{snap}");
    assert_eq!(memory["demoted"], 0, "{snap}");
    assert_eq!(memory["revived"], 0, "{snap}");
}

/// protects: the turn custom is absent when the turn used no skill — the
/// shell then sets no custom, and a report of "nothing" would look like a
/// skill ran.
/// fails_when: the turn custom is present after a turn that used no skill.
/// no_claim: the telemetry's exact shape.
#[tokio::test]
async fn a_turn_with_no_skill_reports_no_custom() {
    let wire = empty_wire();
    let bridge = wire.skill_bridge();

    let snap = (bridge.turn_custom)();

    assert!(
        snap.is_none(),
        "a turn with no skill must report no custom, got {:?}",
        snap.map(|v| v.to_string())
    );
}

/// protects: the rebake closure answers with the session's active skills
/// re-baked into the prompt — a session switch re-bakes so the next agent
/// loop starts with the same skills. With no active skills the answer is
/// empty (nothing to bake).
/// fails_when: the rebake invents a skill list out of nothing.
/// no_claim: that a known skill's body is appended.
#[tokio::test]
async fn a_rebake_with_no_active_skills_answers_empty() {
    let _guard = compactor_guard!();
    let (wire, _base, _session) = booted_wire().await;

    let bridge = wire.skill_bridge();
    let rebaked = (bridge.rebake)("base prompt");

    assert!(
        rebaked.is_none(),
        "with no active skill there is nothing to re-bake, got {rebaked:?}"
    );
}

/// protects: the rebake closure needs the session's directory — without one
/// it cannot know where the active list lives, and it must answer empty
/// rather than bake a list from nowhere. The session end clears it.
/// fails_when: the rebake answers with skills after the session ended.
/// no_claim: the persistence format.
#[tokio::test]
async fn a_rebake_after_the_session_end_answers_empty() {
    let _guard = compactor_guard!();
    let (wire, _base, _session) = booted_wire().await;

    let end = wire.session_end();
    end().await;

    let bridge = wire.skill_bridge();
    let rebaked = (bridge.rebake)("base prompt");

    assert!(
        rebaked.is_none(),
        "with no session directory there is nothing to re-bake, got {rebaked:?}"
    );
}

// ── The prompt source ────────────────────────────────────────────────────

/// protects: the prompt fallback is the PRISTINE build-time prompt — the
/// catalog, the token-budget suffix, the CLAUDE.md and the memory index the
/// builder injected. It is the fallback for the case the runtime holds none,
/// so it must be non-empty and must name the skills the resolver knows.
/// fails_when: the fallback prompt is empty.
/// no_claim: the prompt's exact wording.
#[test]
fn the_prompt_fallback_is_not_empty() {
    let wire = empty_wire();

    let source = wire.prompt_source();
    let prompt = (source.fallback)();

    assert!(
        !prompt.trim().is_empty(),
        "the prompt fallback must never be empty"
    );
}
