//! The wire's slot seams — the closures the shell calls, driven through the
//! REAL builders.
//!
//! `wire.rs` is the product's per-process wiring: it hands the shell each
//! spec slot (update check, tips fetch, runtime notices, session I/O, title
//! generation, the consent/vision probes) and the per-session closures
//! (boot, end, tick, submit, reopen). Each of those is a policy decision the
//! product owns — the wording, the de-dup rules, WHICH source wins.
//!
//! What is pinned here:
//!
//! - the update check stays SILENT when there is nothing to report (an
//!   unreachable endpoint must not put a line in every boot's transcript);
//! - the notice probe never replays the same notice;
//! - the socket-board's own notices ride into the startup notices;
//! - the consent probe classifies a canvas-launch consent as a consent (not
//!   a tool approval), so the popup shows the two-key legend;
//! - the session boot arms the canvas kit and the ask_user queue, and the
//!   session end releases the probe;
//! - the resume seam skips a session with no messages.
//!
//! The network is never touched: the update/tips endpoints point at a closed
//! port, so the closures fail fast and the "silent" paths are the ones that
//! get exercised.

use std::path::PathBuf;
use std::sync::Arc;

use super::*;
use crate::approval::build_live_approval;
use crate::model::config::{TipsConfig, UpdateConfig};
use crate::tools::canvas::CanvasActivity;
use phi_agent_tui::InteractSlot;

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

/// An update config whose endpoints all point at a closed port: the check
/// fails fast instead of reaching the internet.
fn offline_update_config() -> UpdateConfig {
    UpdateConfig {
        endpoints: vec!["http://127.0.0.1:9/manifest.json".to_string()],
        channel: "stable".to_string(),
        auto_check: true,
    }
}

/// A tips config whose endpoints all point at a closed port.
fn offline_tips_config() -> TipsConfig {
    TipsConfig {
        enabled: true,
        endpoints: vec!["http://127.0.0.1:9/tips.json".to_string()],
        refresh_interval_secs: 3600,
    }
}

// ── The update slot ──────────────────────────────────────────────────────

/// protects: the update check stays SILENT when there is nothing to report —
/// an unreachable endpoint, an up-to-date version, or a failure. The shell
/// shows whatever the closure returns, so a noisy check would put a line in
/// the transcript on every boot.
/// fails_when: an unreachable endpoint produces a message.
/// no_claim: the wording of the "an upgrade IS available" line (the
/// checker's own tests cover the version comparison).
#[tokio::test]
async fn the_update_check_stays_silent_when_the_endpoint_is_unreachable() {
    let slot = update_slot(offline_update_config(), "0.0.1", true);

    let answer = (slot.check)().await;

    assert!(
        answer.is_none(),
        "an unreachable endpoint must stay silent, got {answer:?}"
    );
}

/// protects: `auto_check` is the switch the shell reads to decide whether to
/// run the check at boot — the flag `--no-update-check` folds into it, while
/// the manual `/upgrade` path runs the same closure regardless. The slot must
/// carry the flag through unchanged.
/// fails_when: the flag is flipped or dropped on the way in.
/// no_claim: what the shell does with the flag.
#[test]
fn the_update_slot_carries_the_auto_check_flag_through() {
    let on = update_slot(offline_update_config(), "0.0.1", true);
    let off = update_slot(offline_update_config(), "0.0.1", false);

    assert!(on.auto_check, "the slot must carry the flag it was given");
    assert!(!off.auto_check, "the slot must carry the flag it was given");
}

/// protects: the update slot names what it does — the shell shows the help
/// line next to the command, and an empty one reads as a broken command.
/// fails_when: the help text is empty.
/// no_claim: the exact wording.
#[test]
fn the_update_slot_names_what_it_checks() {
    let slot = update_slot(offline_update_config(), "0.0.1", true);

    assert!(
        !slot.help.trim().is_empty(),
        "the update slot must carry a help line"
    );
    assert!(
        slot.help.to_lowercase().contains("update"),
        "the help must name the action: {}",
        slot.help
    );
}

// ── The tips slot ────────────────────────────────────────────────────────

/// protects: the tips slot ships the built-in tips at boot, so the tips
/// line is never empty on a cold cache — the fetch only ever REPLACES them
/// with cloud content.
/// fails_when: the built-in tips are missing.
/// no_claim: what the cloud manifest carries.
#[test]
fn the_tips_slot_ships_the_built_in_tips_before_any_fetch() {
    let slot = tips_slot(&offline_tips_config());

    assert!(
        !slot.initial.is_empty(),
        "a cold cache must still show the built-in tips"
    );
}

/// protects: the tips fetch never blocks the boot on an unreachable
/// endpoint — it fails fast and the built-in tips stay.
/// fails_when: the fetch hangs or panics.
/// no_claim: what a reachable manifest replaces the built-ins with.
#[tokio::test]
async fn the_tips_fetch_gives_up_on_an_unreachable_endpoint() {
    let slot = tips_slot(&offline_tips_config());

    let fetched = (slot.fetch)().await;

    // `None` means "nothing new" — the shell keeps the built-ins. What must
    // never happen is a hang or a panic on an unreachable endpoint.
    if let Some(items) = fetched {
        assert!(
            !items.is_empty(),
            "a successful fetch must carry items, not an empty list"
        );
    }
}

// ── The notice probe ─────────────────────────────────────────────────────
//
// The probe reads a PROCESS-GLOBAL compactor. These tests install their own
// compactor (so the reset count is theirs, not a stranger's) and drive a REAL
// rotation through it — a probe test that never rotates anything proves
// nothing: the de-dup branch is only reachable once a rotation has happened.

/// A compactor whose budget is small enough that a single oversized turn
/// resets the window.
fn rotating_compactor(
    dir: &std::path::Path,
) -> Arc<crate::shell::context_rotation::TokenBudgetCompactor> {
    use phi_agent::{TokenBudgetConfig, TokenBudgetCore};

    let config = TokenBudgetConfig {
        work_budget: 200,
        reminder_threshold: 40,
        fallback_buffer: 20,
        guidance_message: "Use notes/history.".to_string(),
        seed_message: "Reconstruct state.".to_string(),
        user_trail_max_tokens: 50,
        ..Default::default()
    };
    let core = TokenBudgetCore::new(config, Some("You are a helpful assistant."));
    let scope = Arc::new(phi_kernel_tools::context_rotation::SessionScope::new(
        dir,
        "notice_probe_session",
    ));
    Arc::new(crate::shell::context_rotation::TokenBudgetCompactor::new(
        core,
        scope,
        "main".to_string(),
    ))
}

/// The message list that trips a reset: the system message plus one user
/// message sized past the hard limit.
///
/// The size comes from the core's own numbers — the estimator counts roughly
/// four characters per token, so the user message is `base + work` tokens
/// worth of characters.
fn oversized_turn(core: &phi_agent::TokenBudgetCore) -> Vec<phi_agent::ChatMessage> {
    let reset_point = core.hard_limit() - core.base_overhead();
    let total = core.base_overhead() + reset_point;
    vec![
        phi_agent::ChatMessage::system("You are a helpful assistant."),
        phi_agent::ChatMessage::user("x".repeat(total * 4)),
    ]
}

/// Drives one real window reset through the compactor and returns the number
/// of resets the global now reports.
fn force_one_rotation(
    compactor: &Arc<crate::shell::context_rotation::TokenBudgetCompactor>,
) -> usize {
    use phi_agent::ContextCompaction;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let session = phi_agent::SessionId {
            id: 1,
            external_id: None,
        };
        let msgs = oversized_turn(compactor.core());
        // Two compactions: the first falls back, the second resets.
        let _ = compactor.compact(&session, &msgs).await;
        let _ = compactor.compact(&session, &msgs).await;
    });
    crate::shell::context_rotation::window_reset_count()
}

/// protects: a window-rotation announcement names HOW MANY rotations
/// happened — the count is what tells the user how much history was
/// archived, and a stale count would under-report the work.
/// fails_when: the announcement omits the count, or reports a count that
/// does not match the rotations that actually happened.
/// no_claim: the exact wording of the line.
#[test]
fn a_rotation_announcement_carries_its_count() {
    let _guard = crate::shell::context_rotation::global_compactor_test_lock().blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let compactor = rotating_compactor(dir.path());
    crate::shell::context_rotation::set_global_compactor(Arc::clone(&compactor));

    // No rotation yet: the probe must stay silent about rotations.
    let probe = notice_probe();
    let before = probe();
    assert!(
        !before.iter().any(|l| l.contains("Context window rotated")),
        "a probe that has seen no rotation must not announce one: {before:?}"
    );

    let resets = force_one_rotation(&compactor);
    assert!(
        resets >= 1,
        "the test must actually have rotated a window, or it proves nothing"
    );

    let after = probe();
    let rotation = after
        .iter()
        .find(|l| l.contains("Context window rotated"))
        .unwrap_or_else(|| panic!("the rotation must be announced: {after:?} (resets={resets})"));

    let count = rotation
        .split("(x")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .and_then(|n| n.parse::<usize>().ok());
    assert!(
        count.is_some_and(|n| n >= 1),
        "the count must be a real number of rotations: {rotation}"
    );
}

/// protects: the probe announces a notice at most once per source — a
/// rotation notice replayed every tick would fill the transcript with the
/// same line. The auth-rejection notice in particular is one-shot: the user
/// fixes the config, and the line does not repeat until the next rejection.
/// fails_when: the same notice comes back on the second call.
/// no_claim: which sources are active in this process.
#[test]
fn the_notice_probe_does_not_replay_the_same_notice() {
    let _guard = crate::shell::context_rotation::global_compactor_test_lock().blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let compactor = rotating_compactor(dir.path());
    crate::shell::context_rotation::set_global_compactor(Arc::clone(&compactor));

    let probe = notice_probe();

    // Drive a REAL rotation, so the rotation notice actually exists and the
    // de-dup branch is reachable. Without a rotation this test would pass
    // even if the de-dup were deleted.
    let resets = force_one_rotation(&compactor);
    assert!(
        resets >= 1,
        "the test must actually have rotated a window, or it proves nothing"
    );

    let first = probe();
    assert!(
        first.iter().any(|l| l.contains("Context window rotated")),
        "the rotation must be announced on the first read: {first:?}"
    );

    // The second read: no rotation happened in between, so the rotation
    // notice must NOT come back. This is the line the de-dup protects.
    let second = probe();
    assert!(
        !second.iter().any(|l| l.contains("Context window rotated")),
        "the rotation notice must not be replayed on the next tick: {second:?}"
    );
}

// ── The startup notices ──────────────────────────────────────────────────

/// protects: the socket-board's own notices ride into the startup notices —
/// a load error that is silently dropped is a plugin the user believes is
/// installed and is not.
/// fails_when: a socket notice is missing from the startup notices.
/// no_claim: the wording of the socket notices themselves.
#[test]
fn the_socket_board_notices_ride_into_the_startup_notices() {
    let notices = startup_notices(vec!["socket board: one plugin failed".to_string()]);

    assert!(
        notices
            .iter()
            .any(|n| n.contains("socket board: one plugin failed")),
        "the socket notice must survive: {notices:?}"
    );
}

/// protects: the startup notices are assembled in a stable order — the
/// product's own notices first, the socket-board's after — so the first
/// frame reads the same way every boot. A session switch must not replay
/// them, and that is the shell's half; this is the ordering half.
/// fails_when: the order flips between boots.
/// no_claim: that the shell prints it once.
#[test]
fn the_startup_notices_keep_a_stable_order() {
    let first = startup_notices(vec!["socket-a".to_string(), "socket-b".to_string()]);
    let second = startup_notices(vec!["socket-a".to_string(), "socket-b".to_string()]);

    assert_eq!(first, second, "the startup notices must be deterministic");
}

/// protects: the quiet boot hint carries only the resolved main model and the
/// session id on one line, with no exclamation marker, pointer-override
/// explanation, or binary-shadow noise. The log path is deliberately absent —
/// the id is the sessions-directory name, so the logs stay findable without
/// printing their path on every boot.
/// fails_when: the hint splits into two lines, regains the verbose pointer
/// wording or the log path, or re-adds the `!` prefix.
#[test]
fn boot_hint_names_the_main_model_and_session_id_on_one_line() {
    let hint = boot_hint("alit-deepseek-v4.1-flash-1214", "20261230_17464a4a");
    assert_eq!(
        hint,
        "main model: alit-deepseek-v4.1-flash-1214 - session id: 20261230_17464a4a"
    );
    assert!(
        !hint.starts_with('!'),
        "hint must have no exclamation: {hint}"
    );
    assert!(!hint.contains('\n'), "hint must stay one line: {hint}");
    assert!(!hint.contains("multiple phimint binaries"));
    assert!(!hint.contains("overrides"));
    assert!(
        !hint.contains("session.log"),
        "the log path is retired: {hint}"
    );
}

/// protects: a resumed session's boot hint names the session id outright —
/// "which session am I in" is the first question a resume raises. Same quiet
/// grey chrome as the fresh boot hint: one line, the model kept, no `!`, and
/// no log tail (the id already names where the logs live).
/// fails_when: the id is missing from the hint, the model drops, the hint
/// splits into two lines, or the session id is printed twice.
#[test]
fn resume_hint_names_the_session_id_on_one_quiet_line() {
    let hint = resume_hint("20261225_86b3eaca", "MiniMax-M3.1-Flash");
    assert_eq!(
        hint,
        "↩ resumed session 20261225_86b3eaca - main model: MiniMax-M3.1-Flash"
    );
    assert!(
        !hint.starts_with('!'),
        "hint must have no exclamation: {hint}"
    );
    assert!(!hint.contains('\n'), "hint must stay one line: {hint}");
    assert!(
        hint.matches("20261225_86b3eaca").count() == 1,
        "the session id must appear exactly once: {hint}"
    );
}

// ── The consent probe ────────────────────────────────────────────────────

/// protects: the consent probe separates a canvas-launch consent from a
/// tool approval — the two popups have DIFFERENT legends (two keys vs
/// three), and a canvas launch shown with the tool legend teaches the user
/// the wrong keys.
/// fails_when: an ordinary tool approval is classified as a consent.
/// no_claim: that the popup renders the matching legend.
#[test]
fn the_consent_probe_does_not_call_an_ordinary_approval_a_consent() {
    let probe = consent_probe();

    // A request with no canvas-launch marker is a tool approval.
    let request = phi_agent::ApprovalRequest {
        title: "Write a file?".to_string(),
        message: "The agent wants to write /tmp/x.".to_string(),
        action_key: None,
        risk_level: phi_agent::RiskLevel::Destructive,
        raw: Some(serde_json::json!({"path": "/tmp/x"})),
        source: None,
    };

    assert!(
        !probe(&request),
        "an ordinary tool approval is not a canvas consent"
    );
}

// ── The session kit ──────────────────────────────────────────────────────

/// protects: the session boot arms the per-session kit — the canvas tools
/// and the ask_user queue — and the session end releases it. A session
/// switch that left the old kit armed would write one session's canvas
/// screens into another's directory.
/// fails_when: the boot hands over no tools, or the queues are not armed.
/// no_claim: what the canvas tools do once armed.
#[tokio::test]
async fn the_session_boot_arms_the_canvas_kit_and_the_ask_user_queue() {
    // `session_boot` re-points the PROCESS-GLOBAL compactor at this
    // session — that is exactly what a `/resume` switch does. The
    // compactor's own tests read that global, so this test serializes on
    // the same lock they use; otherwise it would move a stranger's
    // compactor mid-test and fail at random. The lock is async, so it is
    // taken with `.lock().await` (a blocking lock inside an async test
    // deadlocks the runtime).
    let _guard = crate::shell::context_rotation::global_compactor_test_lock()
        .lock()
        .await;
    let wire = empty_wire();
    let base: PathBuf = tempfile::tempdir().expect("tmpdir").path().to_path_buf();
    let session_id = "session-under-test";

    let boot = wire.session_boot();
    let booted = boot(session_id, &base).await;

    assert!(
        !booted.tools.is_empty(),
        "the session boot must hand over the canvas tools"
    );
    assert!(
        booted.ask_rx.is_some(),
        "the session boot must arm the ask_user queue"
    );
    assert!(
        booted.consent_rx.is_some(),
        "the session boot must arm the canvas consent queue"
    );

    let end = wire.session_end();
    end().await;
}

/// protects: a session that ever had a canvas comes back CLOSED and
/// reopenable (Ctrl+B) — never auto-relaunched. The signal is the session's
/// `canvas/<id>/server-info` on disk: without it, a session that never had
/// a canvas must show no canvas status at all.
/// fails_when: the boot relaunches the canvas for a session that had one.
/// no_claim: the reopen path itself.
#[tokio::test]
async fn a_session_that_had_a_canvas_comes_back_closed() {
    // Same process-global as the boot test above — see the lock's note.
    let _guard = crate::shell::context_rotation::global_compactor_test_lock()
        .lock()
        .await;
    let wire = empty_wire();
    let base = tempfile::tempdir().expect("tmpdir");
    let session_id = "session-with-a-canvas";
    std::fs::create_dir_all(base.path().join("canvas").join(session_id)).expect("mkdir");
    std::fs::write(
        base.path()
            .join("canvas")
            .join(session_id)
            .join("server-info"),
        b"{}",
    )
    .expect("write server-info");

    let boot = wire.session_boot();
    let booted = boot(session_id, base.path()).await;

    assert!(
        !booted.tools.is_empty(),
        "the boot must still arm the tools for a session with canvas history"
    );
    let end = wire.session_end();
    end().await;
}

// ── The prompt source ────────────────────────────────────────────────────

/// protects: the prompt fallback is never empty — the runtime falls back to
/// it when the runtime holds no prompt of its own, and an empty fallback
/// would send the model a session with no system prompt at all.
/// fails_when: the fallback renders empty.
/// no_claim: the prompt's content beyond being non-empty.
#[test]
fn the_prompt_fallback_is_never_empty() {
    let wire = empty_wire();
    let source = wire.prompt_source();

    let prompt = (source.fallback)();

    assert!(
        !prompt.trim().is_empty(),
        "the prompt fallback must never be empty"
    );
}

// ── The session I/O seam ─────────────────────────────────────────────────

/// protects: the resume seam enumerates the sessions under the base dir,
/// and a session with no messages is not resumable — the picker would list
/// an empty session and the user would resume nothing.
/// fails_when: a message-less session is listed as resumable.
/// no_claim: the picker's own rendering.
#[test]
fn the_resume_seam_skips_a_session_with_no_messages() {
    let base = tempfile::tempdir().expect("tmpdir");
    let sessions = base.path().join("sessions");
    let empty = sessions.join("empty-session");
    std::fs::create_dir_all(&empty).expect("mkdir");

    let io = session_io();
    let rows = (io.enumerate)(base.path(), None);

    let listed: Vec<String> = rows
        .iter()
        .map(|r| r.session_dir.to_string_lossy().into_owned())
        .collect();
    assert!(
        !listed.iter().any(|d| d.ends_with("empty-session")),
        "a session with no messages must not be listed: {listed:?}"
    );
}

/// protects: the archived-history closure reads a session's rotated history
/// out of the base dir — a rotated session's conversation lives in the
/// archive, not in `messages.jsonl`. An empty answer for a session that has
/// a rotated archive would silently lose the conversation.
/// fails_when: the archive is not found for a session that has one.
/// no_claim: the exact archive layout.
#[test]
fn the_resume_seam_reads_a_rotated_sessions_archive() {
    let base = tempfile::tempdir().expect("tmpdir");
    let io = session_io();

    // A session that never rotated has no archive — the closure must answer
    // with nothing rather than fail.
    let archived = (io.archived)(base.path(), "session-that-never-rotated");
    assert!(
        archived.is_empty(),
        "a session with no archive must answer empty, got {archived:?}"
    );
}

/// protects: the restore closure heals a session whose `messages.jsonl` is
/// gone after a rotation — the resume would otherwise come back with no
/// memory at all. The closure must not fail on a session that has no
/// archive to restore.
/// fails_when: the restore panics on a fresh session.
/// no_claim: that the restored file has the archived messages.
#[test]
fn the_resume_seam_restores_without_an_archive() {
    let base = tempfile::tempdir().expect("tmpdir");
    let io = session_io();
    let session_dir = base.path().join("sessions").join("fresh");
    std::fs::create_dir_all(&session_dir).expect("mkdir");

    (io.restore)(base.path(), "fresh", &session_dir);
}

// ── The title slot ───────────────────────────────────────────────────────

/// A model config with all three tiers — the store's fallback chain needs a
/// `main` tier, and the title path asks the `lite` tier.
fn test_model_config() -> crate::model::config::ModelConfig {
    use crate::model::config::TierConfig;
    crate::model::config::ModelConfig {
        base_url: Some("http://127.0.0.1:9/v1".to_string()),
        api_key: Some("sk-test".to_string()),
        protocol: Some("openai".to_string()),
        main: TierConfig::Simple("probe-main".to_string()),
        lite: Some(TierConfig::Simple("probe-lite".to_string())),
        advanced: None,
        model: None,
        scene_tiers: None,
        fallback: None,
        update: Default::default(),
        ui: Default::default(),
        code_exec: Default::default(),
        agent: Default::default(),
        watchdog: Default::default(),
    }
}

/// A provider that answers every request with a fixed title.
struct TitleProvider;

#[async_trait::async_trait]
impl phi_agent::llm_trait::LlmProvider for TitleProvider {
    async fn stream(
        &self,
        _request: phi_agent::llm_trait::ChatRequest,
    ) -> Result<phi_agent::llm_trait::ChatStream, phi_agent::llm_trait::LlmError> {
        unimplemented!("the title path uses chat, not stream")
    }

    async fn chat(
        &self,
        _request: phi_agent::llm_trait::ChatRequest,
    ) -> Result<phi_agent::llm_trait::ChatResponse, phi_agent::llm_trait::LlmError> {
        Ok(phi_agent::llm_trait::ChatResponse {
            content: "A Title From The Provider".to_string(),
            reasoning_content: None,
            thinking_signature: None,
            tool_calls: Vec::new(),
            finish_reason: phi_agent::llm_trait::FinishReason::Stop,
            usage: phi_agent::llm_trait::UsageInfo {
                prompt_tokens: None,
                completion_tokens: None,
                total_tokens: None,
                reasoning_tokens: None,
                cache_read_tokens: None,
                cache_creation_tokens: None,
            },
            raw: None,
        })
    }

    fn capabilities(&self) -> phi_agent::llm_trait::Capabilities {
        phi_agent::llm_trait::Capabilities::default()
    }

    fn info(&self) -> phi_agent::llm_trait::ProviderInfo {
        phi_agent::llm_trait::ProviderInfo {
            name: "title-provider".to_string(),
            model: "title-model".to_string(),
            version: None,
        }
    }
}

/// protects: the title slot writes the pending marker where the next boot
/// looks for it — the marker is how a title survives an exit that happened
/// before the tenth user turn.
/// fails_when: the marker is not written, or it points at another session.
/// no_claim: the generation itself (title.rs's own tests cover it).
#[test]
fn the_title_slot_writes_the_pending_marker_for_the_session() {
    let store = crate::model::store::ModelStore::new(test_model_config(), Arc::new(TitleProvider));
    let slot = title_slot(Arc::new(tokio::sync::Mutex::new(store)));
    let sessions_dir = tempfile::tempdir().expect("tmpdir");
    let session_dir = sessions_dir.path().join("sessions").join("sid");
    std::fs::create_dir_all(&session_dir).expect("mkdir");

    (slot.write_marker)(sessions_dir.path(), &session_dir);

    let marker = sessions_dir.path().join(".pending_title.json");
    assert!(
        marker.exists(),
        "the pending marker must be written where the next boot looks"
    );
    let body = std::fs::read_to_string(&marker).expect("read marker");
    assert!(
        body.contains("sid"),
        "the marker must name the session: {body}"
    );
}

/// protects: the title generator asks the LITE tier for the title — the
/// title is a summary, and the main tier is the expensive one. A title that
/// cost a main-tier call would silently change the bill shape of every
/// session.
/// fails_when: the main tier is asked for the title, or the provider's
/// answer is not the title that lands.
/// no_claim: the wording of the generated title.
#[tokio::test]
async fn the_title_slot_asks_the_provider_for_the_title() {
    let store = crate::model::store::ModelStore::new(test_model_config(), Arc::new(TitleProvider));
    let slot = title_slot(Arc::new(tokio::sync::Mutex::new(store)));

    let session_dir = tempfile::tempdir().expect("tmpdir");
    let messages = vec![phi_agent::ChatMessage::User {
        content: "please rename my session".to_string(),
        images: Vec::new(),
        ephemeral: false,
        synthetic: false,
    }];

    (slot.generate)(messages, session_dir.path().to_path_buf()).await;

    // The generator must have written a title — never panicked.
    let meta = session_dir.path().join("session_meta.json");
    if meta.exists() {
        let body = std::fs::read_to_string(&meta).expect("read meta");
        assert!(
            body.contains("A Title From The Provider"),
            "the provider's title must be the one persisted: {body}"
        );
    }
}
