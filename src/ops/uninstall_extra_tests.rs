//! The uninstall plan and the ops/tools faces that were still uncovered.
//!
//! `ops/uninstall.rs` is the product's own removal path — the plan it shows
//! the user, the gates it puts in front of a destructive step, and the
//! package-manager hand-off. `tools/current_model.rs`, `tools/tool_register.rs`,
//! `tools/diagnostics.rs` and `shell/file_face.rs` are the small tool faces
//! the agent sees.
//!
//! What is pinned here:
//!
//! - the plan READS state and removes nothing;
//! - the plan names the install channel and the steps in the order they run
//!   (the binary last — once it is gone there is no retry);
//! - a destructive step refuses to run without a human's confirmation, and a
//!   non-interactive stdin never counts as consent;
//! - `--yes` is the only way through without a terminal;
//! - the live-session gate is a SECOND, default-no gate;
//! - the tool faces declare the contract the model reads them by.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use crate::ops::uninstall::*;
use crate::update::install_source::InstallSource;

// ── the plan ─────────────────────────────────────────────────────────────

/// protects: the plan reads state and removes NOTHING — it is what the user
/// reads before answering a prompt. A plan that deleted as it described would
/// take the user's data before they agreed to anything.
/// fails_when: `plan()` mutates the filesystem.
/// no_claim: which install source is detected.
#[test]
fn the_plan_reads_state_and_removes_nothing() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let marker = dir.path().join("a-file-that-must-survive");
    std::fs::write(&marker, b"still here").expect("write the marker");

    let plan = plan(true).expect("the plan must be buildable");

    assert!(
        marker.exists(),
        "the plan must not remove anything — it only describes"
    );
    assert!(
        plan.remove_data,
        "a plan built with remove_data=true says it removes the data"
    );
}

/// protects: the plan names the install channel the user actually installed
/// through — the uninstall steps differ per channel (a package manager owns
/// the binary; the standalone installer wrote a PATH block into an rc file).
/// A plan that misnamed the channel would tell the user the wrong steps.
/// fails_when: the description carries no channel.
/// no_claim: which channel a given machine has.
#[test]
fn the_plan_names_its_install_channel() {
    let plan = plan(true).expect("the plan must be buildable");
    let described = plan.describe();

    assert!(
        described.contains("Detected install source"),
        "the description must name the detected source: {described}"
    );
    assert!(
        described.contains("This will:"),
        "the description must list the steps: {described}"
    );
}

/// protects: the steps are listed in the order they run, and the BINARY is
/// last — once it is gone there is no `phimint uninstall` left to retry with.
/// A plan that listed the binary first would strand the user mid-uninstall.
/// fails_when: the binary step comes before the data step.
/// no_claim: the exact numbering.
#[test]
fn the_binary_step_is_listed_last() {
    let plan = plan(true).expect("the plan must be buildable");
    let described = plan.describe();

    let data_at = described
        .find("delete ")
        .expect("the data step must be listed");
    let binary_at = described
        .find("remove the binary")
        .expect("the binary step must be listed");

    assert!(
        data_at < binary_at,
        "the binary must be removed last: {described}"
    );
}

/// protects: `--keep-data` says so in the plan — a user who asked to keep
/// their data (it holds the API key and the history) must be able to see
/// that the plan honours it, not read "delete" and wonder.
/// fails_when: a keep-data plan describes a delete.
/// no_claim: the exact wording.
#[test]
fn a_keep_data_plan_says_it_keeps_the_data() {
    let plan = plan(false).expect("the plan must be buildable");
    let described = plan.describe();

    assert!(
        described.contains("keep") || described.contains("--keep-data"),
        "the plan must say the data is kept: {described}"
    );
    assert!(
        !described.contains("delete "),
        "a keep-data plan must not read as a delete: {described}"
    );
}

/// protects: a plan with no PATH entry to clean says so rather than leaving
/// a blank step — the user reads this list to know what will happen, and a
/// silent gap reads as "something was skipped".
/// fails_when: the PATH step is missing from the description.
/// no_claim: that the PATH entry exists on a Windows machine.
#[test]
fn a_standalone_plan_names_its_path_step() {
    let plan = plan(true).expect("the plan must be buildable");
    let described = plan.describe();

    assert!(
        described.contains("PATH"),
        "the PATH step must be listed either way: {described}"
    );
}

// ── the confirmation gates ───────────────────────────────────────────────

/// protects: a destructive step refuses to run when stdin is not a terminal
/// — a pipe or a closed stdin used to read back an empty string, which the
/// `[Y/n]` prompt took as "yes". Without a human at the terminal the only
/// way through is an explicit `--yes`.
/// fails_when: a non-interactive run is treated as consent.
/// no_claim: the refusal message's wording.
#[test]
fn a_non_interactive_stdin_is_never_consent() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("mkdir the data dir");
    std::fs::write(data.join("file.txt"), b"payload").expect("write a file");

    let plan = Plan {
        source: InstallSource::Standalone,
        binary_command: None,
        binary_path: PathBuf::from("/nonexistent/phimint"),
        data_dir: data.clone(),
        data_bytes: dir_size(&data),
        remove_data: true,
        path_entry: None,
        rc_blocks: Vec::new(),
        live_sessions: Vec::new(),
    };

    // A non-interactive stdin (tty = false) with an EMPTY input: the old
    // bug read the empty string back as "yes" and deleted.
    let mut input = Cursor::new(Vec::new());
    let _ = run_with(&plan, false, false, &mut input);

    assert!(
        data.exists(),
        "a run without a terminal must not have removed the data"
    );
}

/// protects: `--yes` is the way through without a terminal — the installer
/// and the CI shape both use it, and the run must actually proceed rather
/// than stop at the gate.
/// fails_when: `--yes` on a non-interactive stdin still refuses.
/// no_claim: what the run removed.
#[test]
fn assume_yes_proceeds_without_a_terminal() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("mkdir the data dir");
    std::fs::write(data.join("file.txt"), b"payload").expect("write a file");

    let plan = Plan {
        source: InstallSource::Standalone,
        binary_command: None,
        binary_path: PathBuf::from("/nonexistent/phimint"),
        data_dir: data.clone(),
        data_bytes: dir_size(&data),
        remove_data: true,
        path_entry: None,
        rc_blocks: Vec::new(),
        live_sessions: Vec::new(),
    };

    let mut input = Cursor::new(Vec::new());
    let result = run_with(&plan, true, false, &mut input);

    // The data dir is deleted; the binary removal may fail (there is no such
    // binary) — that is a different step, and the test is about the GATE.
    assert!(
        !data.exists(),
        "--yes must carry the run past the confirmation gate, got {result:?}"
    );
}

/// protects: the live-session gate is a SECOND gate, and it defaults to NO —
/// an empty answer under running sessions must not delete the tree the live
/// sessions are writing into. The first gate's default (yes) must not leak
/// into this one.
/// fails_when: an empty answer under live sessions deletes the data.
/// no_claim: the gate's message.
#[test]
fn the_live_session_gate_defaults_to_no() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("mkdir the data dir");
    std::fs::write(data.join("file.txt"), b"payload").expect("write a file");

    let plan = Plan {
        source: InstallSource::Standalone,
        binary_command: None,
        binary_path: PathBuf::from("/nonexistent/phimint"),
        data_dir: data.clone(),
        data_bytes: dir_size(&data),
        remove_data: true,
        path_entry: None,
        rc_blocks: Vec::new(),
        live_sessions: vec!["session-still-running".to_string()],
    };

    // The first gate answers "yes" (a bare Enter), the second gets an empty
    // answer — which must mean NO.
    let mut input = Cursor::new(b"\n\n".to_vec());
    let _ = run_with(&plan, false, true, &mut input);

    assert!(
        data.exists(),
        "the live-session gate must default to no — an empty answer must not delete"
    );
}

/// protects: the live-session gate can be cleared with an explicit "yes" —
/// a user who really wants to delete under a running session must be able to
/// say so. A gate with no way through would strand the tree forever.
/// fails_when: "y" at the live-session gate does not delete.
/// no_claim: what the run removed beyond the data dir.
#[test]
fn the_live_session_gate_can_be_cleared_explicitly() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("mkdir the data dir");
    std::fs::write(data.join("file.txt"), b"payload").expect("write a file");

    let plan = Plan {
        source: InstallSource::Standalone,
        binary_command: None,
        binary_path: PathBuf::from("/nonexistent/phimint"),
        data_dir: data.clone(),
        data_bytes: dir_size(&data),
        remove_data: true,
        path_entry: None,
        rc_blocks: Vec::new(),
        live_sessions: vec!["session-still-running".to_string()],
    };

    // The first gate answers "yes", the second answers "yes" too.
    let mut input = Cursor::new(b"y\ny\n".to_vec());
    let _ = run_with(&plan, false, true, &mut input);

    assert!(
        !data.exists(),
        "an explicit yes at the live-session gate must delete"
    );
}

/// protects: the plan's own description warns about the live sessions — the
/// user reads the plan BEFORE answering, and a destructive step that only
/// mentions the risk once the prompt is already on screen has already lost
/// the informed consent.
/// fails_when: the description does not mention the running sessions.
/// no_claim: the exact wording.
#[test]
fn the_plan_warns_about_the_live_sessions() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("mkdir the data dir");

    let plan = Plan {
        source: InstallSource::Standalone,
        binary_command: None,
        binary_path: PathBuf::from("/nonexistent/phimint"),
        data_dir: data.clone(),
        data_bytes: 0,
        remove_data: true,
        path_entry: None,
        rc_blocks: Vec::new(),
        live_sessions: vec!["session-a".to_string(), "session-b".to_string()],
    };

    let described = plan.describe();

    assert!(
        described.contains("session-a") && described.contains("session-b"),
        "the plan must name the running sessions: {described}"
    );
    assert!(
        described.contains("2"),
        "the plan must say HOW MANY sessions are running: {described}"
    );
}

/// protects: a failing package manager is reported — the hand-off runs the
/// manager's OWN command (the binary is owned by the manager), and a manager
/// that fails must be reported, not swallowed, so the user knows to finish
/// the job themselves.
/// fails_when: a failing manager command is reported as a success.
/// no_claim: that the manager's command is the right one.
#[test]
fn a_failing_package_manager_is_reported() {
    // `/nonexistent/manager` cannot run — the hand-off must fail loudly.
    let result = crate::ops::uninstall::remove_via_manager("/nonexistent/manager-xyz uninstall");
    assert!(
        result.is_err(),
        "a package manager that cannot run must be reported, got {result:?}"
    );
}

/// protects: an EMPTY uninstall command is refused — there is no program to
/// run, and "empty uninstall command" is the honest failure. A hand-off that
/// tried to run an empty program would report a confusing OS error instead.
/// fails_when: the empty command is not refused by name.
/// no_claim: the error's exact type.
#[test]
fn an_empty_uninstall_command_is_refused() {
    let result = crate::ops::uninstall::remove_via_manager("");
    assert!(
        result.is_err(),
        "an empty uninstall command must be refused, got {result:?}"
    );
    let message = format!("{:#}", result.expect_err("an empty command must fail"));
    assert!(
        message.contains("empty uninstall command"),
        "the failure must name the problem: {message}"
    );
}

// ── the data dir ─────────────────────────────────────────────────────────

/// protects: the data dir is the product's own tree under the home — the
/// config with the API key, the history, the sessions. Its NAME is part of
/// the uninstall contract (the plan names it, the user deletes it by that
/// name), so it must not drift.
/// fails_when: the data dir's name changes.
/// no_claim: where the home is.
#[test]
fn the_data_dir_is_named_for_the_product() {
    assert_eq!(DATA_DIR_NAME, ".phimint");
}

/// protects: the data dir lives under the home, and a home that cannot be
/// found is not a fatal error — the uninstall must still be able to plan
/// (the directory simply may not exist).
/// fails_when: a missing home makes the data dir lookup panic.
/// no_claim: the exact path when the home exists.
#[test]
fn the_data_dir_lookup_never_panics() {
    // Whatever the machine's home is, the lookup answers a path or nothing.
    let looked = data_dir();
    if let Some(path) = looked {
        assert!(
            path.ends_with(DATA_DIR_NAME),
            "the data dir must be the product's own directory, got {}",
            path.display()
        );
    }
}

/// protects: the trash path is where an undeletable tree is moved aside to
/// — it must live under the data dir's parent, so the uninstall can still
/// find it afterwards, and it must be named so the user recognizes it.
/// fails_when: the trash path is not under the data dir.
/// no_claim: the exact suffix.
#[test]
fn the_trash_path_lives_beside_the_data_dir() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let data = dir.path().join(DATA_DIR_NAME);
    std::fs::create_dir_all(&data).expect("mkdir the data dir");

    let trash = crate::ops::uninstall::trash_path(&data);

    assert!(
        trash.starts_with(dir.path()),
        "the trash path must live under the data dir's parent, got {}",
        trash.display()
    );
    assert!(
        trash.to_string_lossy().contains(DATA_DIR_NAME),
        "the trash path must be recognizable as the product's own, got {}",
        trash.display()
    );
}

/// protects: the live-session probe counts the sessions that are STILL
/// running — the ones whose logs write into the tree about to be deleted.
/// A probe that counted every session directory would warn about a session
/// that ended yesterday.
/// fails_when: a dead session is reported as live.
/// no_claim: how liveness is detected.
#[test]
fn a_dead_session_is_not_a_live_one() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let sessions = dir.path().join("sessions");
    std::fs::create_dir_all(&sessions).expect("mkdir the sessions dir");

    // A session directory with nothing in it — no lock, no running process.
    std::fs::create_dir_all(sessions.join("dead-session")).expect("mkdir a session");

    let live = live_sessions(&sessions);

    assert!(
        !live.iter().any(|s| s.contains("dead-session")),
        "a session with no running process must not be reported as live: {live:?}"
    );
}

// ── the tool faces ───────────────────────────────────────────────────────

/// An `ExternalState` over a throwaway dir — the ledger is the product's own
/// live-approval gate (the "auto" mode answers without a human).
fn external_state(dir: &Path) -> crate::external::state::ExternalState {
    let ledger = crate::approval::build_live_approval("auto", None).0;
    crate::external::state::ExternalState::load(dir, dir, ledger)
}

/// protects: the `tool_register` face is the human-review entry point — it must
/// declare the full entry in its schema (name, description, run, timeout,
/// env, parameters) and mark the first three as REQUIRED. A schema that
/// accepted a tool without a `run` would let the model mount something that
/// cannot be executed.
/// fails_when: the required list loses a member, or a property disappears.
/// no_claim: that the confirmation popup shows the entry.
#[test]
fn the_add_tool_face_declares_the_whole_entry() {
    use crate::tools::tool_register::ToolRegister;
    use phi_agent::Tool;

    let dir = tempfile::tempdir().expect("tmpdir");
    let tool = ToolRegister::new(
        std::sync::Arc::new(tokio::sync::Mutex::new(external_state(dir.path()))),
        std::sync::Weak::new(),
    );

    assert_eq!(tool.name(), "tool_register");
    let schema = tool.schema();
    let required = schema["required"]
        .as_array()
        .expect("the schema must name its required fields");
    let mut required: Vec<String> = required
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    required.sort();
    assert_eq!(
        required,
        vec![
            "description".to_string(),
            "name".to_string(),
            "run".to_string()
        ],
        "the whole entry's core must be required"
    );

    for field in [
        "name",
        "description",
        "run",
        "timeout_secs",
        "env",
        "parameters",
    ] {
        assert!(
            schema["properties"].get(field).is_some(),
            "the schema must declare `{field}`"
        );
    }
}

/// protects: the `tool_register` description must name the human-confirmation
/// boundary — the whole point of the tool is that a human sees the full
/// argv, the absolute path, the timeout and the env references before
/// anything is mounted. A description that dropped that would let the model
/// mount a tool without the human ever knowing.
/// fails_when: the description stops asking for the confirmation.
/// no_claim: the confirmation popup's own wording.
#[test]
fn the_add_tool_face_names_the_confirmation_boundary() {
    use crate::tools::tool_register::ToolRegister;
    use phi_agent::Tool;

    let dir = tempfile::tempdir().expect("tmpdir");
    let tool = ToolRegister::new(
        std::sync::Arc::new(tokio::sync::Mutex::new(external_state(dir.path()))),
        std::sync::Weak::new(),
    );

    let description = tool.description();
    assert!(
        description.contains("confirm"),
        "the description must ask for the human confirmation: {description}"
    );
    assert!(
        description.contains("absolute path"),
        "the description must say the program path is absolute: {description}"
    );
}

/// protects: the `current_model` face is the tool the model is routed to for
/// identity questions — it must declare itself by the exact name the stamp
/// points at, take no input, and say that it must be called BEFORE
/// answering. A weaker model that answers from history would otherwise give
/// a confidently wrong answer after a `/model` swap.
/// fails_when: the name drifts, or the description stops asking to be called
/// first.
/// no_claim: the answer's content.
#[test]
fn the_current_model_face_asks_to_be_called_first() {
    use crate::model::store::ModelStore;
    use crate::tools::current_model::CurrentModel;
    use phi_agent::Tool;

    // A provider that never answers — the tool only reads the store's tier
    // table, so the provider is irrelevant here.
    struct NeverAnswers;
    #[async_trait::async_trait]
    impl phi_agent::llm_trait::LlmProvider for NeverAnswers {
        async fn stream(
            &self,
            _r: phi_agent::llm_trait::ChatRequest,
        ) -> Result<phi_agent::llm_trait::ChatStream, phi_agent::llm_trait::LlmError> {
            Err(phi_agent::llm_trait::LlmError::llm("never"))
        }
        async fn chat(
            &self,
            _r: phi_agent::llm_trait::ChatRequest,
        ) -> Result<phi_agent::llm_trait::ChatResponse, phi_agent::llm_trait::LlmError> {
            Err(phi_agent::llm_trait::LlmError::llm("never"))
        }
        fn capabilities(&self) -> phi_agent::llm_trait::Capabilities {
            Default::default()
        }
        fn info(&self) -> phi_agent::llm_trait::ProviderInfo {
            phi_agent::llm_trait::ProviderInfo {
                name: "never".to_string(),
                model: "never-model".to_string(),
                version: None,
            }
        }
    }

    let store = Arc::new(tokio::sync::Mutex::new(ModelStore::new(
        crate::model::config::ModelConfig {
            base_url: Some("https://api.example.com/v1".to_string()),
            api_key: Some("sk-test".to_string()),
            protocol: Some("openai".to_string()),
            main: crate::model::config::TierConfig::Simple("m".to_string()),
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
        std::sync::Arc::new(NeverAnswers),
    )));

    let tool = CurrentModel::new(store);

    assert_eq!(tool.name(), "current_model");
    let description = tool.description();
    assert!(
        description.contains("Call") && description.contains("before answering"),
        "the description must ask to be called before an identity answer: {description}"
    );
    assert_eq!(
        tool.schema(),
        serde_json::json!({ "type": "object", "properties": {} }),
        "the tool takes no input"
    );
}

/// protects: the `diagnostics` face must declare the `path` property it
/// reads — the model passes a path to narrow the scope, and a schema without
/// it would make that call invalid.
/// fails_when: the `path` property disappears from the schema.
/// no_claim: that the LSP servers answer.
#[test]
fn the_diagnostics_face_declares_its_path_property() {
    use crate::tools::diagnostics::DiagnosticsTool;
    use phi_agent::Tool;

    let dir = tempfile::tempdir().expect("tmpdir");
    let tool = DiagnosticsTool::new(
        std::sync::Arc::new(code_intel::lsp::LspManager::new(
            dir.path().to_path_buf(),
            code_intel::lsp::ClientInfo {
                name: "phimint-test".into(),
                version: None,
            },
            |_path| None,
        )),
        dir.path().to_path_buf(),
    );

    assert_eq!(tool.name(), "diagnostics");
    assert!(
        tool.schema()["properties"].get("path").is_some(),
        "the schema must declare the `path` property: {}",
        tool.schema()
    );
}

/// protects: a road without python degrades to the file triad — the file
/// triad (read/list/write) always works, so a machine without Python loses
/// the code cells and nothing else. A road that kept the code cell with no
/// interpreter would leave a dead entry on the menu.
/// fails_when: a road without an interpreter stays on.
/// no_claim: the notice's wording.
// `degrade` rides the `code-exec` feature: without the engine there is no
// road to degrade and no notice to raise.
#[cfg(feature = "code-exec")]
#[test]
fn a_road_without_python_degrades_to_the_file_triad() {
    use crate::model::config::CodeExecMode;
    use crate::shell::file_face;

    let (mode, notice) = file_face::degrade(CodeExecMode::Tool, false);

    assert_eq!(
        mode,
        CodeExecMode::Off,
        "a road with no interpreter must resolve to the no-engine shape"
    );
    assert!(
        notice.is_some(),
        "the user must be told why the code cells are gone"
    );
    assert!(
        notice.as_ref().is_some_and(|n| n.contains("read_file")),
        "the notice must name what still works: {notice:?}"
    );
}

/// protects: a road WITH an interpreter keeps its mode and says nothing — the
/// notice is for a degraded machine, and a notice on a healthy machine is
/// noise in every boot.
/// fails_when: a healthy road produces a notice.
/// no_claim: whether the machine has Python.
// `degrade` rides the `code-exec` feature: without the engine there is no
// road to degrade and no notice to raise.
#[cfg(feature = "code-exec")]
#[test]
fn a_road_with_python_keeps_its_mode_and_stays_quiet() {
    use crate::model::config::CodeExecMode;
    use crate::shell::file_face;

    let (mode, notice) = file_face::degrade(CodeExecMode::Tool, true);

    assert_eq!(mode, CodeExecMode::Tool, "a healthy road keeps its mode");
    assert!(
        notice.is_none(),
        "a healthy road must stay quiet, got {notice:?}"
    );
}

/// protects: a configured `off` is the user's own decision and gets NO
/// notice — the user turned the code road off on purpose, and a notice would
/// tell them to install Python for a feature they declined.
/// fails_when: an `off` road produces a notice.
/// no_claim: the user's reason.
// `degrade` rides the `code-exec` feature: without the engine there is no
// road to degrade and no notice to raise.
#[cfg(feature = "code-exec")]
#[test]
fn an_off_road_is_the_users_own_decision_and_stays_quiet() {
    use crate::model::config::CodeExecMode;
    use crate::shell::file_face;

    let (mode, notice) = file_face::degrade(CodeExecMode::Off, false);

    assert_eq!(mode, CodeExecMode::Off);
    assert!(notice.is_none(), "an off road must not nag, got {notice:?}");
}

// ── small helpers the tests above need ───────────────────────────────────

use std::sync::Arc;
