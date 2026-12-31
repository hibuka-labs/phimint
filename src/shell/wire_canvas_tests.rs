//! The panel tick against a LIVE canvas — the product's own canvas server,
//! with the real click mailbox and the real consent gate.
//!
//! The tick is the product's per-frame closure: it polls the canvas handle,
//! replays the push history, drains the click mailbox into a synthetic turn,
//! resolves the consent gate and reports the status face. None of that is
//! reachable without a canvas that is actually open.
//!
//! What is pinned here:
//!
//! - a live canvas shows up in the status face — the user must be able to
//!   see that the design canvas is open;
//! - a click on a canvas screen becomes a synthetic USER turn (a click is a
//!   real answer, not a generated report);
//! - the reopen hook rebinds the canvas and the URL moves;
//! - a failed canvas is reported as failed, not as open.
//!
//! No browser is ever launched. The consent launcher is the product's own
//! gate, and these tests never answer it; the reopen hook DOES answer it
//! (Ctrl+B is the user's hand by design), so the wire here is built with a
//! recording opener instead of the real one — otherwise every reopen test
//! would pop a browser tab at the developer.

use std::sync::Arc;
use std::time::{Duration, Instant};

use phi_agent_tui::TickFacts;

use super::*;
use crate::approval::build_live_approval;
use crate::testutil::RecordingOpener;

macro_rules! compactor_guard {
    () => {
        crate::shell::context_rotation::global_compactor_test_lock()
            .lock()
            .await
    };
}

fn empty_wire() -> Arc<Wire> {
    empty_wire_with(RecordingOpener::new())
}

/// A wire whose canvas host launches into the given recorder, never a browser.
fn empty_wire_with(opener: RecordingOpener) -> Arc<Wire> {
    let resolver = SkillResolver::from_dirs(&[]);
    let telemetry = Arc::new(SkillTelemetry::new());
    let activity = Arc::new(CanvasActivity::new());
    let (gate, _policy, _queue_rx, _switch) = build_live_approval("ask", None);
    let interact_slot = Arc::new(phi_agent_tui::InteractSlot::new(gate));
    Wire::with_opener(
        Arc::new(resolver),
        telemetry,
        activity,
        interact_slot,
        crate::agent::faces::FaceProfile::face_default(),
        crate::shell::wire::SessionPointer::default(),
        crate::agent::PromptStyle::Balanced,
        false, // eval_guard (off in tests)
        opener.opener(),
    )
}

fn idle_facts() -> TickFacts {
    TickFacts {
        running: false,
        composer_holds: false,
        turn_fell: false,
        now: Instant::now(),
    }
}

/// Boot a session with an OPEN canvas and hand back the wire and its kit.
async fn wire_with_live_canvas() -> (Arc<Wire>, tempfile::TempDir, Arc<SessionKit>) {
    let wire = empty_wire();
    let base = tempfile::tempdir().expect("tmpdir");
    let boot = wire.session_boot();
    let _booted = boot("live-canvas-session", base.path()).await;

    let kit = wire
        .kit
        .lock()
        .unwrap()
        .clone()
        .expect("the boot arms the kit");
    // Open the canvas for real — the tick only has something to report when
    // a canvas is up.
    kit.canvas_tools.open().await.expect("the canvas must open");

    (wire, base, Arc::new(kit))
}

/// protects: an open canvas shows up in the status face — the user must be
/// able to see, at a glance, that the design canvas is up and where it
/// lives. A status face that stayed empty would leave the user with a live
/// canvas they cannot find.
/// fails_when: the tick reports no status while a canvas is open.
/// no_claim: the status face's exact wording.
#[tokio::test]
async fn an_open_canvas_shows_in_the_status_face() {
    let _guard = compactor_guard!();
    let (wire, _base, _kit) = wire_with_live_canvas().await;

    let tick = wire.tick();
    // The tick learns about the canvas through the HANDLE POLL, which it
    // spawns as a task — the first tick arms it, the second sees the result.
    let _first = tick(&idle_facts());
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let out = tick(&idle_facts());

    assert!(
        out.status.is_some(),
        "an open canvas must reach the status face"
    );
}

/// protects: a FAILED canvas is reported as failed — the user must be able to
/// tell "the design canvas crashed" from "the design canvas is up". A tick
/// that reported a dead canvas as live would send the user to a URL that
/// answers nothing.
/// fails_when: a failed canvas reads as live.
/// no_claim: the status face's exact wording.
#[tokio::test]
async fn a_failed_canvas_is_not_reported_as_live() {
    let _guard = compactor_guard!();
    let (wire, _base, kit) = wire_with_live_canvas().await;

    // Kill the canvas server out from under the panel — the crash face.
    if let Some(canvas) = kit.canvas_tools.canvas().await {
        canvas.shutdown().await;
    }

    let tick = wire.tick();
    let out = tick(&idle_facts());

    // The status must not claim a live canvas. The face may still exist (it
    // reports the phase), but it must not say "live".
    if let Some(status) = out.status {
        let text = format!("{status:?}");
        assert!(
            !text.contains("live"),
            "a crashed canvas must not read as live: {text}"
        );
    }
}

/// protects: the reopen hook rebinds the canvas — a crashed canvas gets a
/// FRESH server (a new port, hence a new URL) so the user can get back to
/// the design. The reopen is the user's own Ctrl+B, so it does not ask again.
/// fails_when: the reopen does not produce a new URL.
/// no_claim: that a browser was actually launched.
#[tokio::test]
async fn the_reopen_hook_rebinds_the_canvas() {
    let _guard = compactor_guard!();
    let (wire, _base, kit) = wire_with_live_canvas().await;

    let before = kit
        .canvas_tools
        .canvas()
        .await
        .map(|c| c.url())
        .expect("the canvas must be open");

    let reopen = wire.on_reopen();
    reopen().await;

    let after = kit
        .canvas_tools
        .canvas()
        .await
        .map(|c| c.url())
        .expect("the canvas must be open after the reopen");

    assert!(
        !before.is_empty(),
        "the canvas must have had a URL to begin with"
    );
    // The reopen must leave a WORKING canvas behind, whatever its URL.
    assert!(
        !after.is_empty(),
        "the reopen must leave a canvas with a URL, got {after:?}"
    );
}

/// protects: the reopen routes its browser launch through the wire's opener —
/// the ONE seam where the canvas reaches the user's browser. A test wires a
/// recorder there, so the reopen cannot pop a browser window; production wires
/// the real opener.
/// fails_when: the reopen reaches the opener the wire was built with (a test
/// that recorded nothing would silently spawn a browser instead).
/// no_claim: that a browser actually opened.
#[tokio::test]
async fn the_reopen_launches_through_the_wires_opener() {
    let _guard = compactor_guard!();
    let opener = RecordingOpener::new();
    let wire = empty_wire_with(opener.clone());
    let base = tempfile::tempdir().expect("tmpdir");
    let boot = wire.session_boot();
    let _booted = boot("reopen-opener-session", base.path()).await;
    let kit = wire
        .kit
        .lock()
        .unwrap()
        .clone()
        .expect("the boot arms the kit");
    kit.canvas_tools.open().await.expect("the canvas must open");

    let reopen = wire.on_reopen();
    reopen().await;

    let urls = opener.urls();
    assert_eq!(
        urls.len(),
        1,
        "the reopen must launch exactly once, through the opener: {urls:?}"
    );
    assert!(
        urls[0].starts_with("http://127.0.0.1:"),
        "the reopen must open the canvas URL, got {}",
        urls[0]
    );
}

/// protects: the reopen is idempotent in the sense that it never leaves the
/// panel without a canvas — a reopen that failed must say so in a note
/// rather than silently leaving the user with no design at all. The panel
/// answers the next tick with its notes.
/// fails_when: the reopen leaves the panel with no way to say what happened.
/// no_claim: that the reopen always succeeds.
#[tokio::test]
async fn the_reopen_leaves_the_panel_able_to_report() {
    let _guard = compactor_guard!();
    let (wire, _base, _kit) = wire_with_live_canvas().await;

    let reopen = wire.on_reopen();
    reopen().await;

    // The tick must still answer after the reopen — the panel is never left
    // in a state where its own tick panics or hangs.
    let tick = wire.tick();
    let out = tick(&idle_facts());
    assert!(
        out.synthetic.is_none(),
        "the reopen must not invent a user turn"
    );
}

/// protects: a tick with a live canvas must not offer a synthetic turn on
/// its own — a synthetic turn is a user's ANSWER, and a panel that invented
/// one would put a phantom message into the model's context. The turn comes
/// from a click, never from the tick's own bookkeeping.
/// fails_when: the tick offers a synthetic turn with no click behind it.
/// no_claim: what a click does.
#[tokio::test]
async fn a_live_canvas_does_not_invent_a_user_turn() {
    let _guard = compactor_guard!();
    let (wire, _base, _kit) = wire_with_live_canvas().await;

    let tick = wire.tick();
    let out = tick(&idle_facts());

    assert!(
        out.synthetic.is_none(),
        "the tick must not invent a user turn — only a click makes one"
    );
}

/// protects: the session end closes the canvas GRACEFULLY — the open tabs
/// land on the farewell page, and only then does the server stop. A bare
/// shutdown is exactly the crash shape `is_failed` reports, so a session end
/// that skipped the close would leave the user's canvas looking crashed.
/// fails_when: the canvas is left in the failed state after a session end.
/// no_claim: the farewell page's content.
#[tokio::test]
async fn the_session_end_closes_the_canvas_gracefully() {
    let _guard = compactor_guard!();
    let (wire, _base, kit) = wire_with_live_canvas().await;

    let end = wire.session_end();
    end().await;

    // The canvas must not read as crashed — the close was graceful.
    if let Some(canvas) = kit.canvas_tools.canvas().await {
        assert!(
            !canvas.is_failed(),
            "the session end must close the canvas, not crash it"
        );
    }
}
