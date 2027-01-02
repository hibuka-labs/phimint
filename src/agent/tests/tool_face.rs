//! The init tool face is pinned (2026-11-20 用户拍板).
//!
//! phimint mounts a fixed set at init and only names the rest
//! (`deferred.rs` renders the profile's buckets) — the model loads those on
//! demand via `ToolSearch`. Growing the mounted set is an explicit
//! decision: this file's counts ARE the decision record. Reference point:
//! Claude Code mounts 13; fewer is better. The faces themselves are the
//! embedded profile JSONs (`src/agent/faces/`) — their buckets are pinned
//! in `tests/faces.rs`, the wire they produce is pinned here.

use super::super::*;
use super::support::*;
use phi_agent::llm_trait::LlmProvider;
use std::sync::{Arc, Mutex};

/// The init face, counted on the production-shaped default build (token
/// budget + model store + interact slot + code-exec). 2026-11-20: measured
/// 23 — the face the 2026-11-16 session decided (「挂载 23 / 延迟 15」;
/// a blind-regex edit had silently left 8 zombie deferrals behind and the
/// wire read 15 until they were removed). **Re-pinned 2026-12-05** by the
/// face redesign (tool-adjustment-design §4.1): 13 mounted + 7 trigger-bucket
/// (off the wire until an event mounts them) + 12 named-only (2026-12-10:
/// carried into `face-default.json` verbatim). To mount one more tool,
/// change this number **on purpose** and update
/// notes/tool-adjustment-design.md.
// 2026-12-26: re-pinned 6 → 7 — RepoMap rejoins the resident face (it was
// dead behind ToolSearch: 7/454 sessions used it vs. 118/344 when it rode
// the face).
const INIT_MOUNTED_TOOLS: usize = 7;

/// The named-only roster (face-default's `deferred` bucket), 2026-12-21:
/// 8 entries after `CurrentModel` was withdrawn (identity is stamped
/// directly). The count is the decision record — same discipline as the
/// mounted pin.
// 2026-12-26: re-pinned 8 → 7 — RepoMap moved from deferred to resident.
const NAMED_ONLY_TOOLS: usize = 7;

/// The trigger bucket (face-default's `triggered` bucket): mounted by
/// events, never by init. Same decision-record discipline. **Re-pinned
/// 2026-12-21**: `Diagnostics` withdrawn (hidden code-check push layer).
/// **Re-pinned 2026-12-30**: the `Task` aggregate retired with the task
/// tools (shell-single-tool), leaving History / Notes.
const TRIGGERED_TOOLS: usize = 2;

/// The production-shaped default build (token budget + model store + interact
/// slot + code-exec) driven through one turn, so the mock provider captures
/// exactly what rides the wire at init: the system prompt and the mounted
/// tool definitions. Shared by the face pin, the batch-face pin and the
/// wire-budget pin — one build shape, three decision records. `profile`
/// rides the build the way `--profile` does, and the `AskUser` birth site
/// consults it exactly like `shell::wire`'s session boot does.
///
/// Uses real HOME; assertions avoid depending on user/sibling content.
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
                watchdog: Default::default(),
            },
            provider.clone() as Arc<dyn LlmProvider>,
        ),
    ));
    // The act road's interaction slot (`AskUser` mounts on it) — the live
    // build always passes one, and the face count differs without it.
    let interact_slot = Arc::new(phi_agent_tui::InteractSlot::new(
        Arc::clone(&approval) as Arc<dyn phi_agent::ApprovalHandler>
    ));
    let (agent, _resolver, _telemetry, _bg_registry, _canvas_activity, _face, _memory) =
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
            Default::default(),
            profile.clone(),    // the face under test
            None,               // ttfb_timeout: the shipped default
            None,               // max_turns: the shipped backstop
            None,               // throttle (off in tests)
            Default::default(), // watchdog (design defaults)
            false,              // red_test_guard (off in tests)
            false,              // eval_guard (off in tests)
        )
        .await
        .unwrap();

    // `AskUser` is armed per session at shell boot (`src/shell/wire.rs`),
    // not at build — the decided face counts it, so the pin registers it the
    // same way the boot does and counts it too. A face without `AskUser`
    // never registers (the boot's birth-site skip, mirrored here).
    if profile.has("AskUser") {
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
// The pinned count includes `code_cell`, which only exists when the code
// engine is compiled in. Without `code-exec` the face is legitimately one
// tool smaller, so these pins do not describe that build.
#[cfg(feature = "code-exec")]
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
        names.iter().any(|n| n == "ToolSearch"),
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
    // And exactly the names face-default declares (13/12/7 verbatim — the
    // wire equals the face, not just its count).
    let mut sorted = names.clone();
    sorted.sort();
    let mut resident: Vec<String> = face.resident().map(|s| s.to_string()).collect();
    resident.sort();
    assert_eq!(
        sorted, resident,
        "the wire carries face-default's resident set"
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
/// The wire budget, measured on the **product** prompt: the system prompt
/// with the machine-shaped parts normalized away (see
/// `normalize_budget_prompt` below).
///
/// 2026-12-13: re-pinned from 12334 to 12112. The old number counted the
/// author's own `~/.claude/CLAUDE.md` and the absolute memory root — both
/// machine-shaped, so the pin could only hold on the machine that wrote it
/// (CI measured 12190 and went red for a reason that said nothing about
/// the product). The normalized count is the same on every machine.
// 2027-01-02: re-pinned 14712 -> 15187 (+475 chars) — memory-design-v2 §3.2:
// the product template now substitutes the budgeted grouped projection into
// `{index_content}` and carries the search-gate prose; the normalized count
// keeps only the fixed projection skeleton (workspace heading + search gate,
// workspace label normalized). User-level rows, the sibling directory line and
// the budget-trim hint are dropped whether present or not, so a clean CI HOME
// and a populated developer HOME normalize to the same bytes (verified under
// isolated HOMEs).
// 2027-01-02: re-pinned 15187 -> 15685 (+498 chars) — B1 two-root recall:
// `{user_root}` joins the prompt (both roots named in the read guidance), the
// user root is normalized to `<user_root>` alongside memory_root; re-verified
// under isolated HOMEs (clean, populated user+sibling, this machine) — all
// normalize to 15685.
// 2027-01-02: re-pinned 15685 -> 15797 (+112 chars) — memory-v2 final pass:
// the prompt's delete sentence and `{tools_description}`'s delete/gc bullets
// now name the cold-twin sweep and the gc aging demotion (stale -> `cold/`).
const WIRE_SYSTEM_PROMPT_CHARS: usize = 15797;
// 2026-12-30: re-pinned 14757 → 14712 (−45 chars) — the trigger sentence
// lost its Task clause (shell-single-tool retired the task aggregates).
// 2026-12-28: re-pinned 14693 → 14757 (+64 chars) — the deferred roster now
// says resident tools never drop and never need reopening (the
// 20261226_d7fc5a74 reopen-conflation fix).
// 2026-12-26: re-pinned 14749 → 14693 (−56 chars) — RepoMap left the
// named-only roster, so the deferred roster line the prompt renders lost it.
// 2026-12-26: re-pinned 17117 → 14749 (−2368 chars) — the scaffold tier was
// withdrawn and the Balanced style now rides `system_prompt_general_v1.txt`
// (auto resolves non-Claude models to Balanced), so the default captured
// prompt is the general_v1 prompt.
// 2026-12-25: re-pinned 17022 → 17117 (+95 chars) — the scaffold's
// `mandatory_tool_use` map gained one RepoMap orientation line ("What lives
// where … `RepoMap` first …"); `face_replacements` drops the whole line on
// faces that lack `RepoMap`.
// 2026-12-25: re-pinned 16946 → 17022 (+76 chars) — reply language now belongs
// to one static prompt line ("Match the user's language"); the per-call
// `<reply-language>` detection + injection anchor is deleted (it re-asserted
// itself every LLM call, and machine follow-ups pushed as real user messages
// could flip its detection away from the user's actual language).
// 2026-12-24: re-pinned 14013 → 16946 (system prompt) — auto defaults now route
// non-Claude models to scaffold/Hermes (low/mid tiers), so the default captured
// prompt is the scaffold prompt. Scaffold identity now says "AI agent" rather
// than "coding agent" (balanced stays available as an explicit override).
// 2026-12-18: re-pinned 28275 → 28187 (−88 bytes) — the purpose merge gave
// code_cell one intent slot (per-cell `purpose`) and retired the injected
// call-level `purpose`: two slots became one on purpose.
// 2026-12-20: re-pinned 12937 → 12943 (+6 bytes) — the tool-surgery wording
// pass added the Cell-belt line to `execute_command`'s description
// (phi-kernel-tools `local_shell.rs`); schema bytes moved with it on purpose.
// 2026-12-21: re-pinned 16827 → 16368 (system prompt) and 11304 → 11301
// (tools schema) — PascalCase tool names (ToolSearch/AskUser/…) and the
// `Memory` merge shrink the resident wire (`memory_list`/`memory_delete`
// retire; prompt memory block rewrites to point at `Read MEMORY.md`).
// 2026-12-21: re-pinned 11301 → 11314 (+13 bytes) — Shell's description
// then named the aggregate `Task(action="input")` (both retired 2026-12-30).
// 2026-12-30: re-pinned (shell-single-tool) — Shell's description became
// platform-assembled teaching (pid/output_file handles, kill channel); the
// task tools left the face entirely.
// 2026-12-21: re-pinned 16152 → 15976 (system prompt) — `CurrentModel` left
// the deferred roster, `Diagnostics` left the trigger sentence, and the
// identity stamp answers directly instead of routing to a tool.
// 2026-12-21: re-pinned 11314 → 11399 (tool schema) — Edit's description
// dropped the retired Diagnostics wording (−81 bytes) and gained
// replace-vs-write routing guidance (+166 bytes).
// 2026-12-23: re-pinned 15976 → 14013 (system prompt) — the balanced prompt
// is the GPT review prompt and the scaffold prompt is the adapted Hermes
// prompt; the dead finishing switch and the stale `## In the codebase`
// heading were removed.
// 2026-12-26: re-pinned 11399 → 12827 (+1428 bytes) — RepoMap rejoined the
// resident wire on every face (schema + description bytes now counted).
// 2026-12-31: re-pinned 13351 -> 13649 (+298 bytes) — the watchdog sentence
// grew into a mechanism-truth block (what the eye catches / what belongs in
// the command itself; watchdog-focus section 1, no-prohibition knowledge).
// 2026-12-31: re-pinned 13649 -> 13432 (-217 bytes) -- the watchdog block
// trimmed to one sentence (no-prohibition knowledge, attention over armor).
// 2026-12-31: re-pinned 13432 -> 13247 (-185 bytes) -- the watchdog sentence
// leaves the agent's face entirely (three-step trim: block -> one line ->
// zero; the notes are self-identifying input, provenance is not the
// model's concern).
// 2026-12-31: re-pinned 13247 -> 13415 (+168 bytes) -- the phantom-name copy
// fixes: Read/Edit descriptions speak the current wire names (Edit
// replace/write instead of edit_file/write_file), Read's empty-file/EOF
// note and offset example, Edit's path required-in-every-mode wording.
const WIRE_TOOLS_SCHEMA_BYTES: usize = 13415;
// 2026-12-30: re-pinned 13247 → 13351 (+104 bytes) — the long-run watchdog's
// one agent-facing sentence joined the Shell description (common part, both
// platform variants; watchdog-focus §1).
// 2026-12-30: re-pinned 12847 → 13247 (+400 bytes) — Shell's description
// became the platform-assembled teaching (handles, kill channel, input
// file); the model still sees exactly one platform's copy.
// 2026-12-28: re-pinned 12827 → 12847 (+20 bytes) — ToolSearch's description
// now says resident tools never drop and that an unknown name lists the real
// tools (the 20261226_d7fc5a74 honesty fix).

/// Value: protects=the §3.7 budget table's wire totals (system prompt +
/// tool schema bytes); fails_when=the captured totals drift without this
/// pin moving; why_new=review F11 — the named capture had no assertion;
/// seam=capture_init_wire; no_claim=token estimates (byte/char counts only).
// The pinned count includes `code_cell`, which only exists when the code
// engine is compiled in. Without `code-exec` the face is legitimately one
// tool smaller, so these pins do not describe that build.
#[cfg(feature = "code-exec")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wire_budget_totals_pinned() {
    let _guard = crate::shell::context_rotation::global_compactor_test_lock()
        .lock()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let (system_prompts, tools) =
        capture_init_wire(&tmp, &crate::agent::faces::FaceProfile::face_default()).await;
    let system_chars: usize = system_prompts
        .iter()
        .map(|s| normalize_budget_prompt(s, tmp.path()).chars().count())
        .sum();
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

/// The budget measures the **product** prompt, so the two machine-shaped
/// parts of it are normalized away before counting.
///
/// Without this the pin could only ever be true on the machine that wrote
/// it: the system prompt carries (a) the user's own `~/.claude/CLAUDE.md`
/// and (b) the memory root's absolute path
/// (`~/.claude/projects/<slug-of-workspace-path>/memory/`, twice). Both
/// change with the home directory and the workspace path, so the same
/// commit measured 12334 chars on the author's Mac and 12190 on CI — a
/// red that said nothing about the product.
///
/// The replacements keep the length contribution of each part stable
/// while removing the machine's identity from the count: the memory root
/// becomes a fixed-length placeholder, and the instruction section (the
/// user's own files, appended after a `---` fence) is dropped, because it
/// is the user's content and not the product's prompt at all. The grouped
/// memory projection is reduced to its environment-independent skeleton
/// (the `### this workspace (<workspace>)` heading and the search gate): the
/// workspace slug label is normalized, while the `### user-level` rows (the
/// user's own `~/.claude/memory`), the `### other workspaces` directory line
/// (the user's sibling projects) and any budget-trim hint are dropped whether
/// present or not — so a clean CI HOME and a populated developer HOME
/// normalize to the same bytes.
///
/// Test-only helper: it assumes the pin fixture (an empty workspace
/// projection plus a single instruction fence); other captures must extend it
/// before reuse.
fn normalize_budget_prompt(prompt: &str, workspace: &std::path::Path) -> String {
    // The instruction section is the user's own files: each one is appended
    // after a `---` fence and trails a `<!-- source: FILENAME -->` label.
    // It is user content, not the product's prompt, so it leaves the count.
    // Only the section carrying that label is dropped — the other fences in
    // the prompt separate product sections (memory, multi-agent) and stay.
    let mut product_part = prompt.to_string();
    if let Some(fence) = product_part.find("\n\n---\n\n") {
        let after = fence + "\n\n---\n\n".len();
        let next_fence = product_part[after..].find("\n\n---\n\n");
        let section_end = after + next_fence.unwrap_or(product_part.len() - after);
        if product_part[after..section_end].contains("<!-- source: ") {
            product_part.replace_range(fence..section_end, "");
        }
    }
    // The memory root appears twice in the memory block. It is an absolute
    // path — `<home>/.claude/projects/<slug>/memory` — and BOTH halves of it
    // follow the machine: the home directory, and the slug, which is derived
    // from the workspace path (`project_slug`: every non-alphanumeric char
    // becomes `-`). Its length therefore differs per machine and per
    // workspace, and it is spelled with the OS separator (`/` on unix, `\`
    // on Windows).
    //
    // So the run is replaced by asking the framework for the exact path it
    // substituted, rather than by matching the path's shape: the same
    // `MemoryConfig::claude_compatible` the builder used, for the same
    // workspace. That is exact on every platform — no separator guessing.
    let memory_root = MemoryConfig::claude_compatible(workspace)
        .memory_root
        .display()
        .to_string();
    product_part = product_part.replace(&memory_root, "<memory_root>");
    // The user-level store root follows HOME the same way (B1 puts it into the
    // recall guidance, so it must be normalized too).
    if let Some(user_root) = crate::paths::home_dir_opt().map(|h| h.join(".claude").join("memory"))
    {
        product_part = product_part.replace(&user_root.display().to_string(), "<user_root>");
    }
    // The projection's workspace heading carries the same slug as its parent
    // directory; normalize the label so the pin does not depend on the temp
    // workspace path's length.
    if let Some(label) = memory_root
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .nth(1)
    {
        product_part = product_part.replace(
            &format!("### this workspace ({label})"),
            "### this workspace (<workspace>)",
        );
    }
    // Drop environment-shaped projection content (existence-independent):
    //  - the budget-trim hint exists only when user rows were trimmed;
    //  - `### user-level` rows live in the user's own `~/.claude/memory`;
    //  - `### other workspaces` mirrors the user's sibling projects dir.
    product_part = product_part
        .split_inclusive('\n')
        .filter(|line| !line.contains("rows trimmed by budget"))
        .collect();
    if let Some(start) = product_part.find("### user-level\n") {
        let end = product_part[start..]
            .find("\n### ")
            .map(|i| start + i + 1)
            .unwrap_or(product_part.len());
        product_part.replace_range(start..end, "");
    }
    if let Some(start) = product_part.find("### other workspaces\n") {
        let body_start = start + "### other workspaces\n".len();
        let end = product_part[body_start..]
            .find('\n')
            .map(|i| body_start + i + 1)
            .unwrap_or(product_part.len());
        product_part.replace_range(start..end, "");
    }
    product_part
}
/// The names face-lite drops — the sweep list for the batch-face pin below.
/// Derived, not transcribed: whatever the face does not carry must be
/// absent from the wire and untaught in the prompt (the old `SWE_DENY`
/// long list was this set by hand).
fn names_off(face: &crate::agent::faces::FaceProfile) -> Vec<&'static str> {
    crate::agent::faces::KNOWN_TOOLS
        .iter()
        .copied()
        .filter(|n| !face.has(n))
        .collect()
}

/// Value: protects=the batch-run face — an unattended SWE run must never be
/// handed the human picker (one `AskUser` call can stall a batch; the
/// wrap-up-nudge incident of 2026-12-09 is this same class), while the rest
/// of the tool catalog mirrors face-default through `ToolSearch` + the
/// named-only roster. face-lite pins 5/8/3 + `wrap_up_nudge: off`.
/// fails_when=an absent name rides the wire, survives in the prompt, the
/// roster drops, or the behavior switch moves. why_new=the face profile is
/// new. seam=capture_init_wire with face-lite; the counterfactual probe is
/// `the_init_tool_face_is_pinned` — same capture, face-default.
// The pinned count includes `code_cell`, which only exists when the code
// engine is compiled in. Without `code-exec` the face is legitimately one
// tool smaller, so these pins do not describe that build.
#[cfg(feature = "code-exec")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_face_lite_face_is_pinned() {
    let _guard = crate::shell::context_rotation::global_compactor_test_lock()
        .lock()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let face = crate::agent::faces::FaceProfile::face_lite();
    assert_eq!(
        face.behavior().wrap_up_nudge,
        Some(crate::agent::wrap_up::WrapUpWindow::Off),
        "an unattended run never gets the wrap-up nudge (6/0/6 + off is the pin)"
    );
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

    // Exactly the 6 resident tools; RepoMap rejoined 2026-12-26, `ListFiles`
    // is still gone (menu-tax sweep, 2026-12-18). A change is a decision
    // (update this pin and the face JSON together).
    let mut expected: Vec<String> = face.resident().map(|s| s.to_string()).collect();
    expected.sort();
    assert_eq!(names, expected, "face-lite is its resident set (6 tools)");
    assert_eq!(names.len(), 6, "face-lite is 6 mounted tools");

    // The prompt teaches the face it has: no absent name anywhere (tool
    // teaching is always `backticked` — sweep every name off the face), the
    // surviving purpose tool taught alone, the trigger sentence intact.
    let prompt = system_prompts.join("\n");
    for gone in names_off(&face) {
        assert!(
            !prompt.contains(&format!("`{gone}`")),
            "the prompt must not teach `{gone}` on this face:\n{prompt}"
        );
    }
    // The mounted schemas are teaching too — sweep them (names and
    // descriptions alike). Known limitation, documented on `faces`: a
    // *trigger-bucket* tool's description may still name an absent tool
    // (e.g. `NotesRead` teaches `NotesWrite`) — those mount on events and
    // their prose lives with the tool impl, outside this seam.
    // Name claim: the wire must not REGISTER an off-face tool. Description
    // claim: prose must not name one in backticks (the teach form).
    let wire_names: Vec<&str> = tools
        .iter()
        .filter_map(|d| d["function"]["name"].as_str())
        .collect();
    let wire = serde_json::to_string(&tools).unwrap();
    for gone in names_off(&face) {
        assert!(
            !wire_names.contains(&gone),
            "the wire must not carry `{gone}` on this face: {wire}"
        );
        assert!(
            !wire.contains(&format!("`{gone}`")),
            "the wire must not teach `{gone}` on this face: {wire}"
        );
    }
    assert!(
        prompt.contains("Multi-Agent Capabilities"),
        "the sub-agent teaching rides with Agent on the batch face:\n{prompt}"
    );
    assert!(
        prompt.contains("persistent memory"),
        "the memory block rides with Memory on the batch face:\n{prompt}"
    );
    assert!(
        prompt.contains("Some tools are available but their schemas are not loaded"),
        "the named-only roster reaches the batch face:\n{prompt}"
    );
    assert!(
        !prompt.contains("`AskUser`"),
        "the unattended batch face never teaches the human picker:\n{prompt}"
    );
    assert!(
        !prompt.contains("must carry a `purpose`"),
        "purpose teaching moved to the schema throat:\n{prompt}"
    );
    assert!(
        prompt.contains("They arrive on their own"),
        "the trigger sentence stays on this face:\n{prompt}"
    );
}
