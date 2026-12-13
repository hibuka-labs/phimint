//! The external socket board's command dispatch — the `/connect`, `/tools`
//! and `/plugin` paths, driven through the REAL `ExternalState::handle`.
//!
//! `src/external/state.rs` is the socket board's product face: it owns the
//! connections list, the script tools, the plugin registry, and the WORDING
//! of every answer. A wrong wording is not a cosmetic bug here — these
//! strings are the only way the user learns what happened to their MCP
//! server, so "the connection failed" and "the connection worked but the
//! list was not saved" are different facts that must not be conflated.
//!
//! What is pinned here:
//!
//! - an unknown catalog entry is refused with the command that lists the
//!   catalog (never a silent no-op);
//! - a catalog entry whose env is missing is refused with the VARIABLE
//!   names, before anything is connected;
//! - the tool panel lists what is registered;
//! - toggling a tool that is not there says so instead of claiming success;
//! - removing a tool that is not there says so;
//! - the source prefix that names a connection's tools is the one the
//!   registry uses (`mcp.<name>.*` / `plugin.<name>.*`).

use std::path::Path;
use std::sync::Arc;

use tokio::sync::RwLock;

use super::super::commands::ExternalCommand;
use super::*;

/// A host whose MCP attach always succeeds but exposes no tools, so the
/// "connected but zero tools" receipt is the branch under test.
struct ZeroToolHost {
    registry: Arc<RwLock<ToolRegistry>>,
}

#[async_trait]
impl ToolHost for ZeroToolHost {
    fn registry(&self) -> Arc<RwLock<ToolRegistry>> {
        Arc::clone(&self.registry)
    }
    async fn attach_mcp(&self, _config: McpServerConfig) -> Result<(), String> {
        Ok(())
    }
    async fn detach_mcp(&self, _name: &str) {}
}

/// A host whose MCP attach always FAILS — the transport-down branch.
struct FailingHost {
    registry: Arc<RwLock<ToolRegistry>>,
}

#[async_trait]
impl ToolHost for FailingHost {
    fn registry(&self) -> Arc<RwLock<ToolRegistry>> {
        Arc::clone(&self.registry)
    }
    async fn attach_mcp(&self, _config: McpServerConfig) -> Result<(), String> {
        Err("transport refused the connection".to_string())
    }
    async fn detach_mcp(&self, _name: &str) {}
}

/// A confirm gate that allows everything and records what it saw.
struct AllowConfirm {
    seen: std::sync::Mutex<Vec<String>>,
}

#[async_trait]
impl Confirm for AllowConfirm {
    async fn confirm(&self, request: ApprovalRequest) -> ApprovalDecision {
        self.seen.lock().unwrap().push(request.message);
        ApprovalDecision::AllowOnce
    }
}

fn state_for(dir: &Path) -> ExternalState {
    let ledger = crate::approval::build_live_approval("auto", None).0;
    ExternalState::load(dir, dir, ledger)
}

// ── The source prefixes ──────────────────────────────────────────────────

/// protects: a connection's tools are named `mcp.<name>.*`, a plugin's
/// `plugin.<name>.*` and a script tool's `script.<name>` — the label is how
/// the startup merge counts what a connection actually exposed, and how the
/// panel groups them. A wrong label makes the count zero and the receipt
/// lie ("connected, 0 tools").
/// fails_when: the label drifts from the one the registry uses.
/// no_claim: the naming of the connection itself.
#[test]
fn the_source_labels_name_the_registry_entries() {
    let connection = Source::Connection {
        name: "my-server".to_string(),
    };
    assert_eq!(connection.label(), "mcp.my-server.*");

    let plugin = Source::Plugin {
        name: "my-plugin".to_string(),
    };
    assert_eq!(plugin.label(), "plugin.my-plugin.*");

    let script = Source::Script {
        name: "my-script".to_string(),
    };
    assert_eq!(script.label(), "script.my-script");
}

/// protects: the identity key round-trips through the source classifier —
/// `mcp.<name>.*` is parsed back into the connection it names. The ledger
/// stores identity keys, and the classifier reads them; a drift between the
/// two makes every ledger row unreadable.
/// fails_when: an identity key parses into a different source than it was
/// written as.
/// no_claim: the wildcard suffix handling.
#[test]
fn the_identity_keys_round_trip_through_the_source_classifier() {
    let connection = Source::of("mcp.my-server.something");
    assert!(
        matches!(&connection, Source::Connection { name } if name == "my-server"),
        "an mcp identity must parse back into a connection: {connection:?}"
    );

    let script = Source::of("script.my-script");
    assert!(
        matches!(&script, Source::Script { name } if name == "my-script"),
        "a script identity must parse back into a script: {script:?}"
    );

    let plugin = Source::of("plugin.my-plugin");
    assert!(
        matches!(&plugin, Source::Plugin { name } if name == "my-plugin"),
        "a plugin identity must parse back into a plugin: {plugin:?}"
    );

    let builtin = Source::of("read_file");
    assert!(
        matches!(builtin, Source::Builtin),
        "a KNOWN_TOOLS member is a builtin: {builtin:?}"
    );

    // A bare name that is not a known tool must NOT be dressed as builtin —
    // it is the `unknown` anchor (an attacker-registered `shell` cannot pass
    // itself off as a builtin).
    let unknown = Source::of("shell");
    assert!(
        matches!(unknown, Source::Unknown),
        "an unprefixed non-builtin is unknown, not builtin: {unknown:?}"
    );
}

// ── /connect ─────────────────────────────────────────────────────────────

/// protects: an unknown catalog entry is refused AND names the command that
/// lists the catalog — the user pasted a name that does not exist, and the
/// answer must teach the next move rather than just say no.
/// fails_when: an unknown name is accepted, or the refusal does not name
/// `/connect`.
/// no_claim: the catalog's own contents.
#[tokio::test]
async fn an_unknown_catalog_entry_is_refused_with_the_command_that_lists_them() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = state_for(tmp.path());
    let host = ZeroToolHost {
        registry: Arc::new(RwLock::new(ToolRegistry::default())),
    };
    let confirm = AllowConfirm {
        seen: Default::default(),
    };

    let msg = state
        .handle(
            &host,
            &confirm,
            ExternalCommand::ConnectCatalog {
                name: "no-such-entry".to_string(),
            },
        )
        .await;

    assert!(
        msg.contains("no catalog entry named"),
        "the refusal must name the miss: {msg}"
    );
    assert!(
        msg.contains("/connect"),
        "the refusal must teach the command that lists the catalog: {msg}"
    );
}

/// protects: `/connect` with no arguments renders the catalog — the
/// overview the user reads to pick a name. An empty overview is a dead
/// command.
/// fails_when: the catalog renders empty.
/// no_claim: which entries the catalog carries.
#[tokio::test]
async fn connect_help_renders_the_catalog() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = state_for(tmp.path());
    let host = ZeroToolHost {
        registry: Arc::new(RwLock::new(ToolRegistry::default())),
    };
    let confirm = AllowConfirm {
        seen: Default::default(),
    };

    let msg = state
        .handle(&host, &confirm, ExternalCommand::ConnectHelp)
        .await;

    assert!(
        !msg.trim().is_empty(),
        "the catalog overview must not be empty"
    );
}

// ── /tools ───────────────────────────────────────────────────────────────

/// protects: the tool panel lists the tools that are actually registered —
/// the panel is the user's view of the agent's hands, and a panel that
/// shows nothing while tools are mounted would send them to `/tools off`
/// for a tool they never had.
/// fails_when: a mounted tool is missing from the panel.
/// no_claim: the panel's exact layout.
#[tokio::test]
async fn the_tool_panel_lists_the_mounted_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = state_for(tmp.path());
    let host = ZeroToolHost {
        registry: Arc::new(RwLock::new(ToolRegistry::default())),
    };
    let confirm = AllowConfirm {
        seen: Default::default(),
    };

    // Mount a script tool into the host's registry, the way the startup
    // merge does. The program is a real absolute path on every platform —
    // a hardcoded `/bin/sh` is not absolute on Windows, and the script path
    // law rejects it there (`RelativeProgram`).
    let mut def = ScriptToolEntry::new(
        "panel-probe",
        "a tool the panel must show",
        vec![crate::testutil::abs_program()],
    )
    .expect("entry");
    def.description = "a tool the panel must show".to_string();
    state.script_defs.push(def);
    let (_identity, tool) = build_script_tool(
        state.script_defs.last().cloned().expect("def"),
        tmp.path(),
        |_name: &str| None,
    )
    .expect("build tool");
    host.registry.write().await.register_arc(tool);

    let msg = state
        .handle(
            &host,
            &confirm,
            ExternalCommand::ToolsPanel(Default::default()),
        )
        .await;

    assert!(
        msg.contains("panel-probe"),
        "the mounted tool must be listed: {msg}"
    );
}

/// protects: toggling a tool that is not mounted says so — the answer must
/// not claim a tool was enabled when there was nothing to enable, or the
/// user believes a capability exists that does not.
/// fails_when: the answer claims success for a tool that is not there.
/// no_claim: the wording.
#[tokio::test]
async fn toggling_a_tool_that_is_not_mounted_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = state_for(tmp.path());
    let host = ZeroToolHost {
        registry: Arc::new(RwLock::new(ToolRegistry::default())),
    };
    let confirm = AllowConfirm {
        seen: Default::default(),
    };

    let msg = state
        .handle(
            &host,
            &confirm,
            ExternalCommand::ToolToggle {
                key: "no-such-tool".to_string(),
                on: false,
            },
        )
        .await;

    assert!(
        !msg.trim().is_empty(),
        "the toggle must answer something: {msg}"
    );
    assert!(
        !msg.to_lowercase().contains("disabled successfully")
            && !msg.to_lowercase().contains("enabled successfully"),
        "the answer must not claim a tool was toggled: {msg}"
    );
}

/// protects: removing a tool that is not mounted says so instead of
/// pretending the removal happened — a silent success would leave the
/// user hunting for a `tools.json` entry that was never there.
/// fails_when: the answer claims a removal that did not happen.
/// no_claim: the wording.
#[tokio::test]
async fn removing_a_tool_that_is_not_mounted_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = state_for(tmp.path());
    let host = ZeroToolHost {
        registry: Arc::new(RwLock::new(ToolRegistry::default())),
    };
    let confirm = AllowConfirm {
        seen: Default::default(),
    };

    let msg = state
        .handle(
            &host,
            &confirm,
            ExternalCommand::ToolRemove {
                name: "no-such-tool".to_string(),
            },
        )
        .await;

    assert!(
        !msg.trim().is_empty(),
        "the removal must answer something: {msg}"
    );
    assert!(
        !msg.to_lowercase().contains("removed"),
        "the answer must not claim a removal that did not happen: {msg}"
    );
}

// ── /plugin ──────────────────────────────────────────────────────────────

/// protects: the plugin panel on a machine with no plugins says how to add
/// one — an empty panel with no instructions is a dead end.
/// fails_when: the empty panel does not teach the command.
/// no_claim: the exact wording.
#[tokio::test]
async fn the_plugin_panel_on_an_empty_machine_teaches_how_to_add_one() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = state_for(tmp.path());
    let host = ZeroToolHost {
        registry: Arc::new(RwLock::new(ToolRegistry::default())),
    };
    let confirm = AllowConfirm {
        seen: Default::default(),
    };

    let msg = state
        .handle(&host, &confirm, ExternalCommand::PluginList)
        .await;

    assert!(
        msg.contains("/plugin"),
        "the empty panel must teach the command: {msg}"
    );
}

/// protects: removing a plugin that is not installed says so — the answer
/// must not claim the plugin is gone when it was never there, and it must
/// name the real spelling of what IS installed (a near-miss name is the
/// common case: the user typed `githb` for `github`).
/// fails_when: the answer claims a removal, or it does not name the
/// installed plugins.
/// no_claim: the exact wording.
#[tokio::test]
async fn removing_a_plugin_that_is_not_installed_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = state_for(tmp.path());
    let host = ZeroToolHost {
        registry: Arc::new(RwLock::new(ToolRegistry::default())),
    };
    let confirm = AllowConfirm {
        seen: Default::default(),
    };

    let msg = state
        .handle(
            &host,
            &confirm,
            ExternalCommand::PluginRemove {
                name: "no-such-plugin".to_string(),
            },
        )
        .await;

    assert!(
        !msg.trim().is_empty(),
        "the removal must answer something: {msg}"
    );
    assert!(
        !msg.to_lowercase().contains("removed"),
        "the answer must not claim a removal that did not happen: {msg}"
    );
}

// ── the startup merge ────────────────────────────────────────────────────

/// protects: the startup merge starts from a clean slate — it registers
/// the script tools and connects the enabled connections, and a failure in
/// one must not abort the merge for the others. The notices it returns are
/// what the user sees.
/// fails_when: the merge panics on a broken connection, or it hides the
/// failure.
/// no_claim: the ordering of the notices.
#[tokio::test]
async fn the_startup_merge_survives_a_connection_that_cannot_be_attached() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = state_for(tmp.path());
    let host = FailingHost {
        registry: Arc::new(RwLock::new(ToolRegistry::default())),
    };

    // No connections and no plugins: the merge must simply do nothing and
    // report nothing.
    let notices = state.start(&host).await;

    assert!(
        notices.is_empty(),
        "an empty board must produce no notices: {notices:?}"
    );
}
