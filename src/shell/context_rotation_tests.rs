// Tests for `context_rotation` — split out to keep the shell module inside
// the 1000-line rule. Wired as `mod tests` via `#[path]` from
// `context_rotation.rs`; `use super::*` reaches the shell module.
use super::*;
use tempfile::TempDir;

use phi_agent::TokenBudgetConfig;

fn shell_with(core: TokenBudgetCore, tmp: &TempDir) -> TokenBudgetCompactor {
    let scope = Arc::new(SessionScope::new(tmp.path(), "test_session"));
    TokenBudgetCompactor::new(core, scope, "main".to_string())
}

fn small_core() -> TokenBudgetCore {
    // Minimal boilerplate so the base stays well under the reset point.
    // Budget 200; trail capped at50 so the fresh window (base + trail)
    // always fits under the hard limit (base + 200 + 20).
    let config = TokenBudgetConfig {
        work_budget: 200,
        reminder_threshold: 40,
        fallback_buffer: 20,
        guidance_message: "Use notes/history.".to_string(),
        seed_message: "Reconstruct state.".to_string(),
        user_trail_max_tokens: 50,
        ..Default::default()
    };
    TokenBudgetCore::new(config, Some("You are a helpful assistant."))
}

/// Synchronous wrapper for compact in tests (no actual async I/O needed).
trait CompactSync {
    fn compact_sync(&self, messages: &[ChatMessage]) -> Option<CompactionOutcome>;
}

impl CompactSync for TokenBudgetCompactor {
    fn compact_sync(&self, messages: &[ChatMessage]) -> Option<CompactionOutcome> {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let sid = SessionId {
            id: 1,
            external_id: None,
        };
        rt.block_on(self.compact(&sid, messages))
    }
}

fn work_msgs(core: &TokenBudgetCore, work_tokens: usize) -> Vec<ChatMessage> {
    // Production shape: the conversation list starts with the System
    // prompt message (which a reset preserves). The core subtracts the
    // fixed base from the total, so size the user message to base + work.
    let total = core.base_overhead() + work_tokens;
    vec![
        ChatMessage::system("You are a helpful assistant."),
        ChatMessage::user("x".repeat(total * 4)),
    ]
}

/// Same as [`work_msgs`] plus an assistant turn with a real tool call,
/// so the ledger extractor has something to hand off.
fn work_msgs_with_tools(core: &TokenBudgetCore, work_tokens: usize) -> Vec<ChatMessage> {
    let total = core.base_overhead() + work_tokens;
    vec![
        ChatMessage::system("You are a helpful assistant."),
        ChatMessage::user("x".repeat(total * 4)),
        ChatMessage::Assistant {
            content: Some("reading the readme".into()),
            reasoning_content: None,
            thinking_signature: None,
            tool_calls: Some(vec![phi_agent::llm_trait::ToolCallMessage {
                id: "t1".into(),
                name: "read_file".into(),
                arguments: serde_json::json!({"path": "README.md"}).to_string(),
            }]),
        },
    ]
}

#[test]
fn reset_archives_and_installs_fresh_window() {
    let tmp = TempDir::new().unwrap();
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs(shell.core(), reset_point);

    // One-turn hold: the first crossing asks for the handoff...
    let hold = shell.compact_sync(&msgs).expect("fallback must fire");
    assert_eq!(hold.kind, CompactionKind::Fallback);
    match hold.messages.last().unwrap() {
        ChatMessage::System { content, .. } => assert!(content.contains("closing")),
        _ => panic!("expected fallback message appended at the END"),
    }
    // ...the next check rotates: archive + fresh window.
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    assert_eq!(result.kind, CompactionKind::Reset);
    let result = result.messages;
    // Fresh window: system prompt + window info + user trail + guidance + seed
    assert_eq!(result.len(), 5);
    assert!(
        matches!(&result[0], ChatMessage::System { content, ephemeral: false }
            if content.contains("helpful assistant"))
    );
    // Window info names the replaced window as previous and the fresh one
    // as current — 20261209_5cc2e789 shipped "Previous 001 / Current 001".
    assert!(matches!(&result[1], ChatMessage::System { content, .. }
            if content.contains("Previous context window id: 001")
                && content.contains("Current context window id: 002")));
    // Trail preserves the real user message from the outgoing window.
    assert!(matches!(&result[2], ChatMessage::User { content, .. }
            if content.starts_with("x")));
    assert!(matches!(result.last().unwrap(), ChatMessage::User { .. }));
    assert_eq!(shell.reset_count(), 1);

    // Archive exists for window 001 — full outgoing window incl. system
    let jsonl = tmp
        .path()
        .join("history")
        .join("test_session")
        .join("windows")
        .join("001.jsonl");
    assert!(jsonl.exists());
    assert_eq!(std::fs::read_to_string(&jsonl).unwrap().lines().count(), 2);
}

/// A reset must leave `messages.jsonl` holding the fresh window. It used
/// to *delete* the file (so a resume could not re-inject the archived
/// window), which left a session that rotated and then died with nothing
/// to resume from — unlisted by the picker and blank on resume. Both
/// rotated sessions in `~/.phimint` ended exactly that way.
#[test]
fn reset_leaves_messages_jsonl_restorable() {
    let tmp = TempDir::new().unwrap();
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs(shell.core(), reset_point);

    let _ = shell.compact_sync(&msgs).expect("fallback must fire"); // hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    assert_eq!(result.kind, CompactionKind::Reset);

    let messages_path = tmp
        .path()
        .join("sessions")
        .join("test_session")
        .join("messages.jsonl");
    let stored = std::fs::read_to_string(&messages_path)
        .expect("messages.jsonl must survive a window reset");
    assert!(
        stored.lines().any(|l| !l.trim().is_empty()),
        "messages.jsonl must be non-blank after a reset, got: {stored:?}"
    );

    // The fresh window, not a re-injection of the archived one: the
    // trail's user message is kept, the outgoing work blob is not.
    assert!(
        stored.contains("x"),
        "fresh window must carry the user trail"
    );
    let archived = std::fs::read_to_string(
        tmp.path()
            .join("history")
            .join("test_session")
            .join("windows")
            .join("001.jsonl"),
    )
    .unwrap();
    let outgoing_len = archived.lines().count();
    assert!(outgoing_len > 0);
    assert!(
        stored.lines().count() < outgoing_len + 5,
        "messages.jsonl should hold the fresh window only"
    );
}

/// D1 定案（2026-12-07）：自由文本 `thread_hint.md`（`notes_write` 旧路径，
/// 无固定小节）**降级为机械下限**——不注入其内容；无 plan 时连下限都没有，
/// 种子提示写一份结构化交接（`write_handoff` 是唯一结构化写入口）。
#[test]
fn free_text_thread_hint_degrades_to_floor() {
    let tmp = TempDir::new().unwrap();
    let hint_dir = tmp.path().join("notes").join("test_session").join("main");
    std::fs::create_dir_all(&hint_dir).unwrap();
    std::fs::write(hint_dir.join("thread_hint.md"), "remember the flipbook").unwrap();

    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs(shell.core(), reset_point);

    assert!(shell.compact_sync(&msgs).is_some()); // fallback hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    assert_eq!(result.kind, CompactionKind::Reset);
    let result = result.messages;
    // The hint slot may carry the notes index (the FILE NAME
    // thread_hint.md is legitimate there) — what must never appear is
    // the free text BODY: no fixed sections → mechanical floor.
    for msg in &result {
        if let ChatMessage::System { content, .. } = msg {
            assert!(
                !content.contains("remember the flipbook"),
                "free text must not ride the hint slot: {content}"
            );
        }
    }
    match result.last() {
        Some(ChatMessage::User { content, .. }) => {
            assert!(
                content.contains("write notes/thread_hint.md"),
                "seed tells the model to write a structured handoff, got: {content}"
            );
        }
        _ => panic!("expected seed message"),
    }
}

/// The structured carrier (`write_handoff`'s fixed sections) parses, the
/// §8 block lands in the hint slot and the seed points at it (§9-1).
#[test]
fn structured_thread_hint_seeds_new_window() {
    let tmp = TempDir::new().unwrap();
    let hint_dir = tmp.path().join("notes").join("test_session").join("main");
    std::fs::create_dir_all(&hint_dir).unwrap();
    std::fs::write(
        hint_dir.join("thread_hint.md"),
        "Objective: remember the flipbook\nDecisions:\n\nRejected:\n\nOpen:\n\nNext:\n",
    )
    .unwrap();

    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs(shell.core(), reset_point);

    assert!(shell.compact_sync(&msgs).is_some()); // fallback hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    assert_eq!(result.kind, CompactionKind::Reset);
    let result = result.messages;
    // sys + window_info + handoff + user trail + guidance + seed
    assert_eq!(result.len(), 6, "expected 6 messages");
    match &result[2] {
        ChatMessage::System { content, .. } => {
            assert!(content.contains("<handoff"), "the §8 block, got: {content}");
            assert!(content.contains("remember the flipbook"));
        }
        _ => panic!("expected handoff message"),
    }
    match &result[5] {
        ChatMessage::User { content, .. } => {
            assert_eq!(
                content, "Reconstruct state.",
                "handoff present → seed variant"
            );
        }
        _ => panic!("expected seed message"),
    }
}

/// ③ The hint slot carries a one-line notes index computed AFTER the
/// ledger mirror: the fresh window knows what the notes directory holds
/// without spending tool calls listing it.
#[test]
fn reset_hint_slot_carries_notes_index() {
    let tmp = TempDir::new().unwrap();
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs_with_tools(shell.core(), reset_point);

    assert!(shell.compact_sync(&msgs).is_some()); // fallback hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    assert_eq!(result.kind, CompactionKind::Reset);
    // The mirror lands first, so the index lists the fresh ledger.
    match &result.messages[2] {
        ChatMessage::System { content, .. } => {
            assert!(content.contains("notes/: activity_ledger.md"), "{content}");
        }
        _ => panic!("expected hint slot"),
    }
}

#[test]
fn below_budget_noop_and_no_global_side_effects() {
    let tmp = TempDir::new().unwrap();
    let shell = shell_with(small_core(), &tmp);
    let msgs = work_msgs(shell.core(), 10);
    assert!(shell.compact_sync(&msgs).is_none());
    assert_eq!(shell.reset_count(), 0);
}

/// Issue #33: the outcome must carry the action kind so agent-base can
/// log a nudge append as an append, not as a compaction. One assertion
/// per phase; the append case also pins the byte-identical passthrough
/// (same inputs → prior messages untouched). Band positions derive from
/// the *effective* config — `TokenBudgetCore::new` may clamp the room to
/// the viability floor, so hard-coded token counts would miss the bands.
#[test]
fn outcome_kind_tracks_action_phase() {
    // Phase 1 — within the reminder band: Reminder; the prior history
    // passes through byte-identical, exactly one message appended.
    let tmp = TempDir::new().unwrap();
    let shell = shell_with(small_core(), &tmp);
    let cfg = shell.core().config();
    let near = work_msgs(shell.core(), cfg.work_budget - cfg.reminder_threshold + 20);
    let input = near.clone();
    let outcome = shell.compact_sync(&near).expect("reminder must fire");
    assert_eq!(outcome.kind, CompactionKind::Reminder);
    assert_eq!(outcome.messages.len(), input.len() + 1);
    for (a, b) in outcome.messages.iter().zip(input.iter()) {
        assert_eq!(
            serde_json::to_string(a).unwrap(),
            serde_json::to_string(b).unwrap(),
            "a nudge append must leave prior messages byte-identical"
        );
    }

    // Phase 2 — budget exhausted, inside the fallback buffer (fresh
    // shell: a reminder already sent short-circuits to None).
    let tmp = TempDir::new().unwrap();
    let shell = shell_with(small_core(), &tmp);
    let cfg = shell.core().config();
    let over = work_msgs(shell.core(), cfg.work_budget + cfg.fallback_buffer / 2);
    let outcome = shell.compact_sync(&over).expect("fallback must fire");
    assert_eq!(outcome.kind, CompactionKind::Fallback);
    assert_eq!(outcome.messages.len(), over.len() + 1);

    // Phase 3 — buffer exhausted too: one-turn hold, then the rotation.
    let tmp = TempDir::new().unwrap();
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let out = work_msgs(shell.core(), reset_point);
    let hold = shell.compact_sync(&out).expect("hold must fire");
    assert_eq!(hold.kind, CompactionKind::Fallback);
    let rotated = shell.compact_sync(&out).expect("reset must fire");
    assert_eq!(rotated.kind, CompactionKind::Reset);
    assert_eq!(shell.reset_count(), 1);
}

#[test]
fn reset_injects_ledger_and_mirrors_it_to_notes() {
    let tmp = TempDir::new().unwrap();
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs_with_tools(shell.core(), reset_point);

    assert!(shell.compact_sync(&msgs).is_some()); // fallback hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    assert_eq!(result.kind, CompactionKind::Reset);
    let result = result.messages;
    // sys + window_info + ledger slot + user trail + near band
    // [assistant + tool result] + guidance + seed — S2: the tail's work
    // rides verbatim alongside the trail belt.
    assert_eq!(result.len(), 7);
    match &result[2] {
        ChatMessage::System { content, .. } => {
            assert!(content.contains("<activity_ledger>"));
            assert!(content.contains("- read README.md"));
            assert!(content.contains("Where you left off: reading the readme"));
        }
        _ => panic!("expected ledger message"),
    }
    // Mirrored into notes — `notes_list_files` is never empty at the
    // minimum budget.
    let mirrored = tmp
        .path()
        .join("notes")
        .join("test_session")
        .join("main")
        .join("activity_ledger.md");
    let text = std::fs::read_to_string(&mirrored).unwrap();
    assert!(text.contains("- read README.md"));
}

#[test]
fn reset_hint_carries_plan_state_and_mirrors_it() {
    let tmp = TempDir::new().unwrap();
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let mut msgs = work_msgs_with_tools(shell.core(), reset_point);
    msgs.push(ChatMessage::Assistant {
        content: None,
        reasoning_content: None,
        thinking_signature: None,
        tool_calls: Some(vec![phi_agent::llm_trait::ToolCallMessage {
            id: "p1".into(),
            name: "update_plan".into(),
            arguments: serde_json::json!({
                "objective": "Ship the flipbook export",
                "plan": [{"step": "wire the exporter", "status": "in_progress"}],
            })
            .to_string(),
        }]),
    });

    assert!(shell.compact_sync(&msgs).is_some()); // fallback hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    let result = result.messages;
    match &result[2] {
        ChatMessage::System { content, .. } => {
            assert!(content.contains("<plan>"), "{content}");
            assert!(
                content.contains("Objective: Ship the flipbook export"),
                "{content}"
            );
            assert!(
                content.contains("- [in_progress] wire the exporter"),
                "{content}"
            );
            // Plan travels with the hint, before navigation and the ledger.
            let plan_pos = content.find("<plan>").unwrap();
            let ledger_pos = content.find("<activity_ledger>").unwrap();
            assert!(plan_pos < ledger_pos, "plan must come before the ledger");
        }
        _ => panic!("expected combined hint message"),
    }
    // Mirrored to notes: the plan outlives the window it came from even
    // if the model never calls the tool again.
    let mirrored = tmp
        .path()
        .join("notes")
        .join("test_session")
        .join("main")
        .join("plan_state.md");
    let text = std::fs::read_to_string(&mirrored).unwrap();
    assert!(
        text.contains("Objective: Ship the flipbook export"),
        "{text}"
    );
}

#[test]
fn plan_state_survives_a_quiet_window_via_the_mirror() {
    // Window N carried a plan and mirrored it; window N+1 has no
    // update_plan call at all — the mirror keeps the plan in the hint
    // (the display-only protocol would otherwise forget it here).
    let tmp = TempDir::new().unwrap();
    let hint_dir = tmp.path().join("notes").join("test_session").join("main");
    std::fs::create_dir_all(&hint_dir).unwrap();
    std::fs::write(
        hint_dir.join("plan_state.md"),
        "<plan>\nObjective: Ship the flipbook export\n- [in_progress] wire the exporter\n</plan>",
    )
    .unwrap();

    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs_with_tools(shell.core(), reset_point);

    assert!(shell.compact_sync(&msgs).is_some()); // fallback hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    match &result.messages[2] {
        ChatMessage::System { content, .. } => {
            assert!(
                content.contains("Objective: Ship the flipbook export"),
                "{content}"
            );
        }
        _ => panic!("expected combined hint message"),
    }
}

#[test]
fn ledger_appends_after_llm_thread_hint() {
    let tmp = TempDir::new().unwrap();
    let hint_dir = tmp.path().join("notes").join("test_session").join("main");
    std::fs::create_dir_all(&hint_dir).unwrap();
    // The structured carrier (write_handoff's fixed sections) — the
    // model's semantic hint rides the `<handoff>` block under the new
    // contract (free text degrades to the floor, see
    // `free_text_thread_hint_degrades_to_floor`).
    std::fs::write(
        hint_dir.join("thread_hint.md"),
        "Objective: the flipbook plan\nDecisions:\n\nRejected:\n\nOpen:\n\nNext:\n",
    )
    .unwrap();

    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs_with_tools(shell.core(), reset_point);

    assert!(shell.compact_sync(&msgs).is_some()); // fallback hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    let result = result.messages;
    match &result[2] {
        ChatMessage::System { content, .. } => {
            // The model's semantic hint is preserved, not overwritten,
            // and the fresh mechanical ledger rides along.
            let hint_pos = content.find("the flipbook plan").unwrap();
            let ledger_pos = content.find("<activity_ledger>").unwrap();
            assert!(hint_pos < ledger_pos, "ledger must come after the hint");
        }
        _ => panic!("expected combined hint message"),
    }
}

#[test]
fn global_handle_reports_reset_count() {
    // The global handle is process-wide: any other test that builds an
    // agent with token-budget options installs its own compactor and
    // would overwrite ours mid-test (the reader then sees that other
    // compactor's reset count and the assertion fails at random).
    let _guard = global_compactor_test_lock().blocking_lock();
    let tmp = TempDir::new().unwrap();
    let shell = Arc::new(shell_with(small_core(), &tmp));
    set_global_compactor(Arc::clone(&shell));
    assert_eq!(window_reset_count(), 0);

    let reset_point = shell.core().hard_limit() - shell.core().base_overhead();
    let msgs = work_msgs(shell.core(), reset_point);
    shell.compact_sync(&msgs).expect("fallback must fire"); // hold
    shell.compact_sync(&msgs).expect("reset must fire");
    assert_eq!(window_reset_count(), 1);
}

/// Regression (2026-11-04 incident): after a `/resume` switch the
/// rotation archive and the fresh-window `messages.jsonl` must land in
/// the RESUMED session's trees — not the abandoned bootstrap one — and
/// the window counter must continue the target's archive numbering
/// instead of truncating `windows/001.jsonl`.
#[test]
fn repoint_routes_rotation_and_resumes_numbering() {
    let tmp = TempDir::new().unwrap();
    // The resumed session's past life: one archived window.
    let resumed_windows = tmp.path().join("history/resumed/windows");
    std::fs::create_dir_all(&resumed_windows).unwrap();
    std::fs::write(
        resumed_windows.join("001.jsonl"),
        "{\"window\":1,\"index\":0,\"role\":\"user\",\"content\":\"old\",\"ts\":\"t\"}\n",
    )
    .unwrap();

    // A compactor built on the then-live bootstrap session...
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let scope = Arc::new(SessionScope::new(tmp.path(), "bootstrap"));
    let shell = TokenBudgetCompactor::new(core, scope, "main".to_string());

    // ...switches to the resumed session before any rotation.
    shell.repoint("resumed");

    let msgs = work_msgs(shell.core(), reset_point);
    let _ = shell.compact_sync(&msgs).expect("fallback must fire"); // hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    assert_eq!(result.kind, CompactionKind::Reset);

    // The archive continues the resumed session's numbering (002), and
    // the existing 001 survives byte-for-byte...
    let archived_001 = std::fs::read_to_string(resumed_windows.join("001.jsonl")).unwrap();
    assert!(
        archived_001.contains("old"),
        "existing archive must survive"
    );
    assert!(
        resumed_windows.join("002.jsonl").exists(),
        "rotation must continue the target's numbering, not restart at 001"
    );
    // ...the fresh window's messages.jsonl lands beside the resumed
    // session's files, and the bootstrap tree stays untouched.
    assert!(tmp.path().join("sessions/resumed/messages.jsonl").exists());
    assert!(!tmp.path().join("history/bootstrap").exists());
    assert!(!tmp.path().join("sessions/bootstrap").exists());
}

/// Boot-resume shape: the compactor is constructed on a session that
/// already holds archived windows — the counter must start past them so
/// the first rotation archives 002, not a truncating rewrite of 001.
#[test]
fn construction_seeds_window_id_from_existing_archive() {
    let tmp = TempDir::new().unwrap();
    let windows = tmp.path().join("history/test_session/windows");
    std::fs::create_dir_all(&windows).unwrap();
    std::fs::write(
        windows.join("001.jsonl"),
        "{\"window\":1,\"index\":0,\"role\":\"user\",\"content\":\"old\",\"ts\":\"t\"}\n",
    )
    .unwrap();

    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs(shell.core(), reset_point);
    let _ = shell.compact_sync(&msgs).expect("fallback must fire"); // hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    assert_eq!(result.kind, CompactionKind::Reset);

    assert!(
        windows.join("002.jsonl").exists(),
        "the first rotation after a resume must not rewrite 001"
    );
}

/// The production seam: `Wire::session_boot` calls this every session
/// iteration. It must reach the compactor installed globally (the same
/// instance the stores share their scope with).
#[test]
fn global_repoint_forwards_to_the_compactor() {
    let _guard = global_compactor_test_lock().blocking_lock();
    let tmp = TempDir::new().unwrap();
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let scope = Arc::new(SessionScope::new(tmp.path(), "bootstrap"));
    let shell = Arc::new(TokenBudgetCompactor::new(core, scope, "main".to_string()));
    set_global_compactor(Arc::clone(&shell));

    repoint_current_session("resumed");

    let msgs = work_msgs(shell.core(), reset_point);
    let _ = shell.compact_sync(&msgs).expect("fallback must fire"); // hold
    let result = shell.compact_sync(&msgs).expect("reset must fire");
    assert_eq!(result.kind, CompactionKind::Reset);
    assert!(
        tmp.path()
            .join("history/resumed/windows/001.jsonl")
            .exists(),
        "the global seam must move the compactor's writes"
    );
}

/// Value: protects=§3.8/§11-14 (each rotation snapshots the rolling handoff
/// under thread_hints/); fails_when=the audit trail misses a window;
/// why_new=pins S5; seam=none; no_claim=audit usefulness.
#[test]
fn rotation_snapshots_thread_hint_per_window() {
    let tmp = TempDir::new().unwrap();
    let hint_dir = tmp.path().join("notes").join("test_session").join("main");
    std::fs::create_dir_all(&hint_dir).unwrap();
    std::fs::write(
        hint_dir.join("thread_hint.md"),
        "Objective: flipbook v1\nDecisions:\n\nRejected:\n\nOpen:\n\nNext:\n",
    )
    .unwrap();
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs(shell.core(), reset_point);
    let _ = shell.compact_sync(&msgs).expect("fallback hold");
    let _ = shell.compact_sync(&msgs).expect("reset 1");
    std::fs::write(
        hint_dir.join("thread_hint.md"),
        "Objective: flipbook v2\nDecisions:\n\nRejected:\n\nOpen:\n\nNext:\n",
    )
    .unwrap();
    let _ = shell.compact_sync(&msgs).expect("fallback hold 2");
    let _ = shell.compact_sync(&msgs).expect("reset 2");
    let snaps = hint_dir.join("thread_hints");
    let s1 = std::fs::read_to_string(snaps.join("001.md")).expect("window 1 snapshot");
    let s2 = std::fs::read_to_string(snaps.join("002.md")).expect("window 2 snapshot");
    assert!(
        s1.contains("flipbook v1") && s2.contains("flipbook v2"),
        "per-window versions"
    );
}

/// Value: protects=S6 (reset emits its metrics: the window pair, handoff
/// source + near band + re-read baseline); fails_when=the counters go dark
/// or `to_window` stops advancing past the outgoing id; why_new=pins S6;
///   seam=take_metrics; no_claim=metric quality.
#[test]
fn rotation_metric_emitted_on_reset() {
    let tmp = TempDir::new().unwrap();
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    let msgs = work_msgs_with_tools(shell.core(), reset_point);
    let _ = shell.compact_sync(&msgs).expect("fallback hold");
    let _ = shell.compact_sync(&msgs).expect("reset");
    let m = shell.take_metrics().expect("metrics after reset");
    assert_eq!(m.from_window, 1);
    assert_eq!(
        m.to_window, 2,
        "the fresh window is the advanced id, not the outgoing one"
    );
    assert_eq!(
        m.handoff_source, "none",
        "no handoff written in this window"
    );
    assert!(m.near_messages >= 1, "the tail rode the band");
}

/// Value: protects=B1 (the first window has no previous — no anchors, no
/// handoff, no near band); fails_when=an empty shell is injected;
/// why_new=pins §13-B1 / S7; seam=none; no_claim=first-window UX.
#[test]
fn first_window_has_no_anchors() {
    let core = small_core();
    let old = vec![ChatMessage::system("sys")];
    let msgs = core.build_reset_messages(&old, Default::default(), 1);
    let joined: String = msgs
        .iter()
        .filter_map(|m| match m {
            ChatMessage::System { content, .. } => Some(content.as_str()),
            _ => None,
        })
        .collect();
    assert!(!joined.contains("[id "), "no anchors from nothing");
    assert!(!joined.contains("<handoff"), "no handoff shell");
    assert!(!joined.contains("history(op="), "no recovery pointers");
}

/// Value: protects=§4.3 (every slot's entries carry their own coordinate
/// type: ledger/digest [id N], artifact art_ ids, notes paths);
/// fails_when=a slot ships entries without coordinates; why_new=pins the
/// cross-slot invariant; seam=none; no_claim=coordinate usefulness.
#[test]
fn every_slot_entry_carries_anchor() {
    let tmp = TempDir::new().unwrap();
    let hint_dir = tmp.path().join("notes").join("test_session").join("main");
    std::fs::create_dir_all(&hint_dir).unwrap();
    std::fs::write(hint_dir.join("keep.md"), "note body").unwrap();
    let core = small_core();
    let reset_point = core.hard_limit() - core.base_overhead();
    let shell = shell_with(core, &tmp);
    // The capture body exists — B5 drops ids whose body is gone.
    let captures = tmp
        .path()
        .join("sessions")
        .join("test_session")
        .join("captures");
    std::fs::create_dir_all(&captures).unwrap();
    std::fs::write(captures.join("art_0001"), "spilled body").unwrap();
    let mut msgs = work_msgs_with_tools(shell.core(), reset_point);
    msgs.push(ChatMessage::assistant_tool_call(
        "t2",
        "execute_command",
        r#"{"command":"big"}"#,
    ));
    msgs.push(ChatMessage::tool(
        "t2",
        "artifact art_0001 (stdout, 11 bytes): spilled — obs.fetch('art_0001') for the full body",
    ));
    let _ = shell.compact_sync(&msgs).expect("fallback hold");
    let result = shell.compact_sync(&msgs).expect("reset");
    let hint: String = result
        .messages
        .iter()
        .filter_map(|m| match m {
            ChatMessage::System { content, .. } => Some(content.clone()),
            _ => None,
        })
        .collect();
    assert!(hint.contains("<activity_ledger>"), "ledger present");
    assert!(hint.contains("[id "), "ledger/digest carry item ids");
    assert!(hint.contains("art_0001"), "artifact carries its id");
    assert!(hint.contains("keep.md"), "notes index carries paths");
}
