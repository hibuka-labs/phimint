//! The init tool face is pinned (2026-11-20 用户拍板).
//!
//! phimint mounts a fixed set at init and only names the rest (`deferred.rs`)
//! — the model loads those on demand via `tool_search`. Growing the
//! mounted set is an explicit decision: this file's count IS the decision
//! record. Reference point: Claude Code mounts 13; fewer is better.

use super::super::*;
use super::support::*;
use phi_agent::llm_trait::LlmProvider;
use std::sync::{Arc, Mutex};

/// The init face, counted on the production-shaped default build (token
/// budget + model store + interact slot + code-exec). 2026-11-20: measured
/// 23 — the face the 2026-11-16 session decided (「挂载 23 / 延迟 15」;
/// a blind-regex edit had silently left 8 zombie deferrals behind and the
/// wire read 15 until they were removed). **Re-pinned 2026-12-05** by the
/// face redesign (tool-adjustment-design §4.1): 13 mounted + 6 trigger-bucket
/// (off the wire until an event mounts them) + 12 named-only. To mount one
/// more tool, change this number **on purpose** and update
/// notes/tool-adjustment-design.md.
const INIT_MOUNTED_TOOLS: usize = 13;

/// The named-only roster (deferred.rs `DEFERRED_TOOLS`), 2026-12-05: the six
/// who stayed + five moved in from the old mounted face + `web_fetch`. The
/// count is the decision record — same discipline as the mounted pin.
const NAMED_ONLY_TOOLS: usize = 12;

/// The trigger bucket (deferred.rs `TRIGGERED_TOOLS`): mounted by events,
/// never by init. Same decision-record discipline. **Re-pinned 2026-12-07**:
/// +`write_handoff` (the structured window-handoff writer, review F2/D3 —
/// trigger bucket, mounts at rotation with the look-back tools).
const TRIGGERED_TOOLS: usize = 7;

/// The production-shaped default build (token budget + model store + interact
/// slot + code-exec) driven through one turn, so the mock provider captures
/// exactly what rides the wire at init: the system prompt and the mounted
/// tool definitions. Shared by the face pin, the deny pin and the
/// wire-budget pin — one build shape, three decision records. `deny` rides
/// the build the way the product config does, and the `ask_user` birth site
/// consults it exactly like `shell::wire`'s session boot does.
async fn capture_init_wire(
    tmp: &tempfile::TempDir,
    profile: &std::sync::Arc<crate::agent::faces::FaceProfile>,
) -> (Vec<String>, Vec<serde_json::Value>) {
    let provider = Arc::new(CapturingMockProvider {
        system_prompts: Mutex::new(Vec::new()),
        tools: Mutex::new(Vec::new()),
    });
    let (approval, policy, _approval_rx, _mode) =
        crate::approval::build_live_approval("auto", None);
    let model_store = Arc::new(tokio::sync::Mutex::new(
        crate::model::store::ModelStore::new(
            crate::model::config::ModelConfig {
                base_url: Some("https://api.example.com/v1".to_string()),
                api_key: Some("sk-test".to_string()),
                protocol: Some("openai".to_string()),
                main: crate::model::config::TierConfig::Simple("mock-model".to_string()),
                lite: None,
                advanced: None,
                model: None,
                scene_tiers: None,
                fallback: None,
                update: Default::default(),
                ui: Default::default(),
                code_exec: Default::default(),
                agent: Default::default(),
            },
            provider.clone() as Arc<dyn LlmProvider>,
        ),
    ));
    // The act road's interaction slot (`ask_user` mounts on it) — the live
    // build always passes one, and the face count differs without it.
    let interact_slot = Arc::new(phi_agent_tui::InteractSlot::new(
        Arc::clone(&approval) as Arc<dyn phi_agent::ApprovalHandler>
    ));
    let (agent, _resolver, _telemetry, _bg_registry, _canvas_activity) =
        crate::agent::build::build_with_code_exec(
            crate::model::config::CodeExecMode::Tool,
            Some(interact_slot),
            provider.clone() as Arc<dyn LlmProvider>,
            approval,
            policy,
            1_000,
            tmp.path().to_path_buf(),
            1024,
            "low",
            "mock-model".to_string(),
            vec![tmp.path().join("skills")],
            Some(TokenBudgetOptions {
                budget: 210_000,
                retention_days: 30,
                base_dir: tmp.path().to_path_buf(),
                session_id: "tool-face-pin".to_string(),
            }),
            Some(Arc::clone(&model_store)),
            None,
            None,
            Default::default(),
            profile.clone(), // the face under test
            None,            // ttfb_timeout: the shipped default
        )
        .await
        .unwrap();

    // `ask_user` is armed per session at shell boot (`src/shell/wire.rs`),
    // not at build — the decided face counts it, so the pin registers it the
    // same way the boot does and counts it too. A face without `ask_user`
    // never registers (the boot's birth-site skip, mirrored here).
    if profile.has("ask_user") {
        let (ask_user_tool, _ask_rx) = crate::tools::ask_user::new_ask_user_tool();
        agent
            .runtime()
            .tools_mut()
            .write()
            .await
            .register_arc(ask_user_tool);
    }
    let session = agent.create_session().await;
    agent
        .run_turn(session, "hello", |_ev| Ok(()))
        .await
        .unwrap();

    (
        provider.system_prompts.lock().unwrap().clone(),
        provider.tools.lock().unwrap().clone(),
    )
}

/// Value: protects=the fixed init face — a tool creeping onto the wire
/// without a decision is the 44-tool face coming back. fails_when=the
/// mounted count moves without this number moving. why_new=the face is a
/// product decision (2026-11-20), not an accident of registration order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_init_tool_face_is_pinned() {
    // Token-budget builds install the process-global compactor; hold the
    // lock so no concurrent test swaps the handle underneath us.
    let _guard = crate::shell::context_rotation::global_compactor_test_lock()
        .lock()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let (_system_prompts, tools) =
        capture_init_wire(&tmp, &crate::agent::faces::FaceProfile::face_default()).await;
    let names: Vec<String> = tools
        .iter()
        .map(|d| {
            d["function"]["name"]
                .as_str()
                .unwrap_or_else(|| panic!("tool definition without a name: {d}"))
                .to_string()
        })
        .collect();

    // The named-only set and the trigger bucket are both off the wire at
    // init: nothing in either rides the face until a hand or an event opens
    // it. The opener that loads them does.
    let face = crate::agent::faces::FaceProfile::face_default();
    for name in face
        .deferred()
        .iter()
        .map(|entry| entry.name.as_str())
        .chain(face.triggered())
    {
        assert!(
            !names.iter().any(|n| n == name),
            "`{name}` must not ride the init face"
        );
    }
    assert!(
        names.iter().any(|n| n == "tool_search"),
        "the opener must ride the init face"
    );
    // 设计域撤出 (B-4): the browser/canvas face is gone entirely — not
    // mounted, not named, not openable.
    for name in &names {
        assert!(
            !name.starts_with("browser_") && !name.starts_with("canvas_"),
            "withdrawn `{name}` must not ride the init face"
        );
    }
    assert_eq!(
        names.len(),
        INIT_MOUNTED_TOOLS,
        "the init face is fixed at {INIT_MOUNTED_TOOLS} mounted tools (re-pinned 2026-12-05). \
         Adding one is a decision: update this number and notes/tool-adjustment-design.md. \
         Mounted now: {names:?}"
    );
}

/// protects: the profile buckets are the decision record they claim to be —
/// a silent row in or out moves the wire and must move this pin too.
/// fails_when=the embedded faces drift from the pinned counts. why_new=the
/// trigger bucket is new (design §1.3); the faces are JSON now.
#[test]
fn the_face_buckets_are_pinned() {
    let face = crate::agent::faces::FaceProfile::face_default();
    assert_eq!(
        face.deferred().len(),
        NAMED_ONLY_TOOLS,
        "the named-only roster is a decision record"
    );
    assert_eq!(
        face.triggered().count(),
        TRIGGERED_TOOLS,
        "the trigger bucket is a decision record"
    );
    // No name may live in two buckets — two stories for one tool (the
    // startup validation enforces it; this pins the shipped faces too).
    for name in face.triggered() {
        assert!(
            !face.deferred().iter().any(|e| e.name == name),
            "`{name}` sits in two buckets"
        );
    }
}

/// The wire-budget pin (review F11, design §3.7 起手预算表): the system
/// prompt size and the mounted tool-schema JSON bytes are measured facts the
/// rotation budget rests on — the "记账盲点" delta is exactly these bytes,
/// which `estimate_messages_tokens` never sees. They drift silently when a
/// prompt section or a schema grows; this pin makes the move a decision.
/// Measured 2026-12-07 on the production-shaped default build (skills dir
/// empty) — the same capture the budget table cites.
const WIRE_SYSTEM_PROMPT_CHARS: usize = 12334;
const WIRE_TOOLS_SCHEMA_BYTES: usize = 28275;

/// Value: protects=the §3.7 budget table's wire totals (system prompt +
/// tool schema bytes); fails_when=the captured totals drift without this
/// pin moving; why_new=review F11 — the named capture had no assertion;
/// seam=capture_init_wire; no_claim=token estimates (byte/char counts only).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wire_budget_totals_pinned() {
    let _guard = crate::shell::context_rotation::global_compactor_test_lock()
        .lock()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let (system_prompts, tools) =
        capture_init_wire(&tmp, &crate::agent::faces::FaceProfile::face_default()).await;
    let system_chars: usize = system_prompts.iter().map(|s| s.chars().count()).sum();
    let tools_bytes = serde_json::to_vec(&tools).unwrap().len();
    assert_eq!(
        system_chars, WIRE_SYSTEM_PROMPT_CHARS,
        "system prompt chars drifted — update the §3.7 budget table on purpose"
    );
    assert_eq!(
        tools_bytes, WIRE_TOOLS_SCHEMA_BYTES,
        "tool schema bytes drifted — update the §3.7 budget table on purpose"
    );
}

/// The SWE-testing deny list — the exact set `swe-test/config.swe.json`
/// carries in `agent.tool_face.deny`: the five unattended-run offenders on
/// the resident face (nobody to ask, nobody watching, no delegation budget,
/// no skills to load, no roster left to open) plus the whole named-only
/// roster (memory/notes/web/agent-management noise). The harness file is the
/// product side; this copy is the mechanism's acceptance record.
const SWE_DENY: &[&str] = &[
    "ask_user",
    "update_plan",
    "spawn_agent",
    "skill",
    "tool_search",
    "view_image",
    "send_message",
    "close_agent",
    "list_agents",
    "current_model",
    "tool_register",
    "memory_write",
    "memory_list",
    "memory_delete",
    "notes_write",
    "task_cancel",
    "web_fetch",
];

/// Value: protects=the batch-run face — an unattended SWE run must never be
/// handed a human/delegation/memory tool (one `ask_user` call can stall a
/// batch; the wrap-up-nudge incident of 2026-12-09 is this same class), and
/// the prompt must not teach what the face took away. fails_when=a denied
/// name rides the wire or survives in the prompt, or the survivor set drifts.
/// why_new=the deny seam is new. seam=capture_init_wire with the SWE deny
/// list; the counterfactual probe is `the_init_tool_face_is_pinned` — same
/// capture, empty deny, where every denied name is on that wire.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_swe_deny_face_is_pinned() {
    let _guard = crate::shell::context_rotation::global_compactor_test_lock()
        .lock()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    // The SWE face is `face-lite` (the profile replaces the harness's deny
    // long list — same 8 survivors).
    let face = crate::agent::faces::FaceProfile::face_lite();
    let (system_prompts, tools) = capture_init_wire(&tmp, &face).await;
    let mut names: Vec<String> = tools
        .iter()
        .map(|d| {
            d["function"]["name"]
                .as_str()
                .unwrap_or_else(|| panic!("tool definition without a name: {d}"))
                .to_string()
        })
        .collect();
    names.sort();

    // Exactly the resident survivors, count and names — the SWE face is 8
    // mounted tools (`read_file`/`write_file`/`edit_file`/`list_files`/
    // `search`/`execute_command`/`code_cell`/`repo_map`); a change is a
    // decision (update this pin and the harness file together).
    let mut expected: Vec<String> = face.resident().map(|s| s.to_string()).collect();
    expected.sort();
    assert_eq!(
        names, expected,
        "the SWE face is the resident set minus the deny list (8 tools)"
    );
    assert_eq!(names.len(), 8, "the SWE face is 8 mounted tools");

    // The prompt teaches the face it has: no denied name anywhere (tool
    // teaching is always `backticked` — sweep every denied name), the
    // surviving purpose tool taught alone, the trigger sentence intact.
    let prompt = system_prompts.join("\n");
    for gone in SWE_DENY {
        assert!(
            !prompt.contains(&format!("`{gone}`")),
            "the prompt must not teach `{gone}` on this face:\n{prompt}"
        );
    }
    // The mounted schemas are teaching too — sweep them (names and
    // descriptions alike). Known limitation, documented on `FaceDeny`: a
    // *trigger-bucket* tool's description may still name a denied tool
    // (e.g. `notes_read` teaches `notes_write`) — those mount on events and
    // their prose lives with the tool impl, outside this seam.
    let wire = serde_json::to_string(&tools).unwrap();
    for gone in SWE_DENY {
        assert!(
            !wire.contains(gone),
            "the wire must not carry `{gone}` on this face: {wire}"
        );
    }
    assert!(
        !prompt.contains("In a sub-agent task brief"),
        "the brief teaching goes with its tool:\n{prompt}"
    );
    assert!(
        !prompt.contains("persistent memory"),
        "the memory block goes with its tools:\n{prompt}"
    );
    assert!(
        prompt.contains("One call must carry"),
        "the surviving purpose tool is taught:\n{prompt}"
    );
    assert!(
        prompt.contains("They arrive on their own"),
        "the trigger sentence stays on this face:\n{prompt}"
    );
}
