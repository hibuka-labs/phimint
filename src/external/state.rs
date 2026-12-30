//! Runtime state for external tools: the "patch panel" after merging the
//! five surfaces.
//!
//! Responsibilities (P3 product wiring layer):
//!
//! - **startup merge**: connections.json / tools.json / installed plugins →
//!   registered into the tool table, `${ENV:}` pre-resolved once at
//!   registration (a missing variable is named, a failed connection is never
//!   half-done);
//! - **command execution**: [`ExternalState::handle`] (the semantic body of
//!   [`super::commands`]);
//! - **switch ledger**: per-tool on/off takes effect immediately (unhook /
//!   re-hook in the table); tiers go through the [`LiveApprovalGate`]
//!   management surface;
//! - **human review before install**: plugin installs / agent-written tools
//!   all go through [`Confirm`], popping up the **full picture** (argv or wasm
//!   module + capabilities paths/hosts + timeout + env references); only a
//!   human nod persists it — **never allowed by default**.
//!
//! The main coupling is collected into two small interfaces, [`ToolHost`] /
//! [`Confirm`]: PhiAgent is the host, LiveApprovalGate is the confirmation
//! surface, tests use fakes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use phi_agent::plugin::loader::{PluginLoader, assign_mcp_tool_keys};
use phi_agent::plugin::manifest::{ResolvedCapability, ReviewDigest};
use phi_agent::plugin::{
    PluginMcpServer, PluginRegistry, PluginSource, commit_install, plan_install, remove_plugin,
};
use phi_agent::script_tool::{
    ScriptToolEntry, check_script_file_on_disk, script_file_index, script_file_is_program,
};
use phi_agent::{
    ApprovalDecision, ApprovalRequest, ApprovalTier, McpClient, McpServerConfig, McpToolAdapter,
    McpTransport, RiskLevel, Tool, ToolRegistry, resolve_env_map, system_env,
};
use tokio::sync::RwLock;

use super::connections::{self, ConnectionEntry};
use super::tools_json;
use super::{build_script_tool, connections_path, plugins_root, tools_path};
use crate::approval::LiveApprovalGate;

/// Tool-table host (PhiAgent's runtime face; tests use fakes).
#[async_trait]
pub trait ToolHost: Send + Sync {
    fn registry(&self) -> Arc<RwLock<ToolRegistry>>;
    /// Connect an MCP server and hook `mcp.{server}.*` into the table (the
    /// connection `/connect` owns).
    async fn attach_mcp(&self, config: McpServerConfig) -> Result<(), String>;
    /// Disconnect and unhook `mcp.{server}.*`.
    async fn detach_mcp(&self, name: &str);

    /// This session's face-maintenance state: the MODE declaration
    /// ([`FaceState::profile`](crate::agent::trigger::FaceState::profile)),
    /// the mount ledger (STATE's `dormant`), and the
    /// per-tool `seen` map (LAST USED). Defaults to a detached face so hosts
    /// that never wire one (tests, fakes) still render.
    fn face_state(&self) -> Arc<crate::agent::trigger::FaceState> {
        crate::agent::trigger::FaceState::detached()
    }

    /// The current session's directory (`…/sessions/<id>`) — the panel reads
    /// `session_metrics.json` from it for CALLS. `None` when unknown (tests,
    /// pre-boot), in which case the observability columns degrade to `-` /
    /// `never` rather than lying.
    fn session_dir(&self) -> Option<PathBuf> {
        None
    }
}

/// Human-review-before-install surface (pops the full picture, waits for a
/// human nod). **Always asks** — regardless of the approval tier.
#[async_trait]
pub trait Confirm: Send + Sync {
    async fn confirm(&self, request: ApprovalRequest) -> ApprovalDecision;
}

/// The ledger gate is the confirmation surface: it goes through the same TUI
/// queue as tool approval (the same popup), but
/// [`LiveApprovalGate::confirm_always`] looks at neither tier nor mode —
/// installs always ask a human.
#[async_trait]
impl Confirm for LiveApprovalGate {
    async fn confirm(&self, request: ApprovalRequest) -> ApprovalDecision {
        self.confirm_always(request).await
    }
}

/// Dispatch aliases — foreign names the binary registers over its own tools
/// (`Bash`/`Workdir` → `Shell`, `Write` → `Edit`): models trained on other
/// agents' rosters call these, and a stray call resolves at dispatch instead
/// of failing. A compile-time table for the same reason as
/// [`KNOWN_TOOLS`](crate::agent::faces::KNOWN_TOOLS): a config, MCP server or
/// plugin registration must not be able to borrow the label. Keep in step
/// with the family registered in `src/tools/alias.rs` (its tests pin the two
/// together).
pub const DISPATCH_ALIASES: [(&str, &str); 3] =
    [("Bash", "Shell"), ("Workdir", "Shell"), ("Write", "Edit")];

/// The source of a tool row (the `/tools` panel's "source/namespace" column).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Built-in (bare builtin name; not in the ledger, goes through the
    /// three-tier approval).
    Builtin,
    /// MCP connection from `/connect` (`mcp.{server}.*`).
    Connection { name: String },
    /// Global script tool (`script.{name}`).
    Script { name: String },
    /// Plugin (`plugin.{plugin}.*`).
    Plugin { name: String },
    /// A dispatch alias the binary registers over its own tool (foreign name,
    /// builtin target): the label shows the target so the operator knows what
    /// a stray call will run.
    DispatchAlias { target: &'static str },
    /// Anything else: no known prefix and not a member of
    /// [`KNOWN_TOOLS`](crate::agent::faces::KNOWN_TOOLS).
    /// The old fall-through claimed `Builtin` for every unrecognized name,
    /// which made "builtin" mean "not shaped like an external tool" rather
    /// than "is a real builtin" — an attacker-registered `deploy` looked
    /// exactly like `read_file`. This variant is the truthful anchor.
    Unknown,
}

impl Source {
    /// Determine the source from the identity key.
    pub fn of(identity: &str) -> Self {
        let mut segs = identity.split('.');
        match segs.next() {
            Some("mcp") => Self::Connection {
                name: segs.next().unwrap_or_default().to_string(),
            },
            Some("script") => Self::Script {
                name: segs.next().unwrap_or_default().to_string(),
            },
            Some("plugin") => Self::Plugin {
                name: segs.next().unwrap_or_default().to_string(),
            },
            // A bare name is a builtin only if it is one the binary knows —
            // `KNOWN_TOOLS` is a compile-time array baked into the binary, so
            // tools.json / MCP config / a plugin pack cannot forge membership.
            _ if crate::agent::faces::KNOWN_TOOLS.contains(&identity) => Self::Builtin,
            // The alias table is the same kind of anchor: only the binary's
            // own dispatch aliases earn the label.
            _ => match DISPATCH_ALIASES
                .iter()
                .find(|(alias, _)| *alias == identity)
            {
                Some(&(_, target)) => Self::DispatchAlias { target },
                None => Self::Unknown,
            },
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Builtin => "builtin".into(),
            Self::Connection { name } => format!("mcp.{name}.*"),
            Self::Script { name } => format!("script.{name}"),
            Self::Plugin { name } => format!("plugin.{name}.*"),
            Self::DispatchAlias { target } => format!("alias → {target}"),
            Self::Unknown => "⚠ unknown".into(),
        }
    }
}

/// Plugin runtime: load product + the owning MCP connection (the client must
/// stay alive for the tool rows to be callable).
struct PluginRuntime {
    /// The identity keys this plugin actually hooked into the table
    /// (including keys expanded from its owning MCP server).
    identity_keys: Vec<String>,
    /// The owning MCP server's client (drop = disconnect).
    #[allow(dead_code)] // held for RAII: dropped client kills the connection
    mcp_clients: Vec<Arc<McpClient>>,
}

/// The patch panel itself.
pub struct ExternalState {
    base_dir: PathBuf,
    workspace: PathBuf,
    /// In-memory copy of connections.json (written back via
    /// [`connections::save`]).
    connections: Vec<ConnectionEntry>,
    /// In-memory copy of tools.json.
    script_defs: Vec<ScriptToolEntry>,
    /// Tools that were switched off (the body is kept; switching back on
    /// re-hooks it — takes effect immediately).
    disabled: BTreeMap<String, Arc<dyn Tool>>,
    plugins: BTreeMap<String, PluginRuntime>,
    loader: PluginLoader,
    registry_file: PluginRegistry,
    /// Decent error notices from startup loading (corrupted registry, etc.),
    /// goes into the transcript, never silent.
    startup_notices: Vec<String>,
    /// The ledger management surface (tier query/set + `script.`/`plugin.`
    /// prefix cleanup).
    ledger: Arc<LiveApprovalGate>,
}

impl ExternalState {
    /// Read the two file surfaces (config/ledger/registry each have their own
    /// owner). No registration, no connection — that is [`Self::start`]'s job.
    pub fn load(base_dir: &Path, workspace: &Path, ledger: Arc<LiveApprovalGate>) -> Self {
        let surfaces = super::load_surfaces(base_dir);
        let plugins_root = plugins_root(base_dir);
        // Corrupted registry = report, never silently treat as empty (that is
        // the user's install ledger); but loading is fail-closed: with no
        // pinned integrity, not a single plugin is hooked up.
        let (registry_file, mut startup_notices) = match PluginRegistry::load(
            &PluginRegistry::path_in(&plugins_root),
        ) {
            Ok(registry) => (registry, Vec::new()),
            Err(e) => (
                PluginRegistry::new(),
                vec![format!(
                    "plugin registry unreadable: {e} (no plugins loaded; `plugin add` to re-pin)"
                )],
            ),
        };
        startup_notices.extend(surfaces.notices);
        let loader = match phi_agent::plugin::wasm::WasmRuntime::new() {
            Ok(runtime) => PluginLoader::with_wasm(Arc::new(runtime)),
            Err(_) => PluginLoader::new(),
        };
        Self {
            base_dir: base_dir.to_path_buf(),
            workspace: workspace.to_path_buf(),
            connections: surfaces.connections,
            script_defs: surfaces.script_tools,
            disabled: BTreeMap::new(),
            plugins: BTreeMap::new(),
            loader,
            registry_file,
            startup_notices,
            ledger,
        }
    }

    /// Handle to the ledger gate: the install confirmation surface is this
    /// very thing (the [`Confirm`] impl); the caller takes a copy of the
    /// `Arc` from here and then hands `&mut self` to [`Self::handle`], so the
    /// borrows don't fight.
    pub fn confirm_gate(&self) -> Arc<LiveApprovalGate> {
        Arc::clone(&self.ledger)
    }

    /// Startup merge: script tools → plugins → enabled connections, all
    /// registered/connected. Returns decent error notices (goes into the
    /// transcript; no panics, nothing left half-done).
    pub async fn start(&mut self, host: &dyn ToolHost) -> Vec<String> {
        let mut notices = std::mem::take(&mut self.startup_notices);
        // 1. Global script tools (`${ENV:}` pre-resolved at registration).
        for entry in self.script_defs.clone() {
            match build_script_tool(entry.clone(), &self.workspace, system_env) {
                Ok((_identity, tool)) => {
                    host.registry().write().await.register_arc(tool);
                }
                Err(e) => notices.push(e),
            }
        }
        // 2. Installed plugins (integrity re-verified during load: tampering →
        //    everything disabled + "add it again").
        let names: Vec<String> = self.registry_file.plugins.keys().cloned().collect();
        for name in names {
            match self.load_plugin(host, &name).await {
                Ok(mut msgs) => notices.append(&mut msgs),
                Err(e) => notices.push(e),
            }
        }
        // 3. Enabled connections (missing env → connection fails and says
        //    which one is missing). Startup merge and the `/connect` command
        //    path use the same criterion: connected but 0 tools is a ⚠, not
        //    silence — when the service can't be reached attach returns Err
        //    (the real cause is in e); 0 tools means it answered but came
        //    back empty-handed.
        for entry in self.connections.clone() {
            if !entry.enabled {
                continue;
            }
            match self.connect(host, &entry).await {
                // Success is a receipt too (P3 acceptance finding ①: an N>0
                // startup connect was completely silent — the `✓ … connected`
                // line the `/connect` path prints never existed here).
                Ok(count) => notices.push(connected_report(
                    &format!("`{}`", entry.name),
                    &entry.name,
                    count,
                )),
                Err(e) => notices.push(e),
            }
        }
        notices
    }

    /// Establish one connection (`${ENV:}` pre-resolution → attach). Error
    /// copy is written for the user.
    async fn connect(&self, host: &dyn ToolHost, entry: &ConnectionEntry) -> Result<usize, String> {
        let config = entry
            .server_config(system_env)
            .map_err(|e| format!("connection `{}` not connected: {e}", entry.name))?;
        host.attach_mcp(config)
            .await
            .map_err(|e| format!("connection `{}` not connected: {e}", entry.name))?;
        let count = self
            .count_prefix(host, &format!("mcp.{}.", entry.name))
            .await;
        Ok(count)
    }

    async fn count_prefix(&self, host: &dyn ToolHost, prefix: &str) -> usize {
        let registry = host.registry();
        let guard = registry.read().await;
        guard
            .metadatas()
            .iter()
            .filter(|m| m.name.starts_with(prefix))
            .count()
    }

    /// Command semantic body. Returns the product copy for the transcript.
    pub async fn handle(
        &mut self,
        host: &dyn ToolHost,
        confirm: &dyn Confirm,
        cmd: super::commands::ExternalCommand,
    ) -> String {
        use super::commands::ExternalCommand as C;
        match cmd {
            C::ConnectHelp => super::catalog::render_catalog(),
            C::ConnectCatalog { name } => self.connect_catalog(host, &name).await,
            C::ConnectPaste { text } => self.connect_paste(host, &text).await,
            C::ToolsPanel(view) => tools_panel::render(self, host, &view).await,
            C::ToolToggle { key, on } => self.toggle_tool(host, &key, on).await,
            C::ToolRemove { name } => self.remove_script_tool(host, &name).await,
            C::PluginList => self.render_plugin_panel(host).await,
            C::PluginAdd { source } => self.plugin_add(host, confirm, &source).await,
            C::PluginRemove { name } => self.plugin_remove(host, &name).await,
        }
    }

    // ── /connect ─────────────────────────────────────────────────────────

    async fn connect_catalog(&mut self, host: &dyn ToolHost, name: &str) -> String {
        let Some(entry) = super::catalog::lookup(name) else {
            return format!(
                "no catalog entry named `{name}` — `/connect` lists the catalog; paste a config to add anything else"
            );
        };
        // env readiness criterion (UI: `[env ready]` / `[missing X] — export …`).
        let mut out = format!("● catalog hit: {} · {}", entry.title, entry.description);
        if !entry.required_env.is_empty() {
            out.push_str(&format!(" · needs {}", entry.required_env.join(", ")));
        }
        out.push('\n');
        if let Err(missing) = entry.check_env(system_env) {
            out.push_str(&missing_env_report(name, &missing));
            return out;
        }
        out.push_str("[env ready]\n");
        let conn = entry.to_connection();
        match self.connect(host, &conn).await {
            Ok(count) => {
                self.connections.retain(|c| c.name != conn.name);
                self.connections.push(conn.clone());
                if let Err(e) =
                    connections::save(&connections_path(&self.base_dir), &self.connections)
                {
                    out.push_str(&format!(
                        "⚠ connected but connections.json not saved: {e}\n"
                    ));
                }
                out.push_str(&connected_report(&entry.title, &conn.name, count));
            }
            Err(e) => out.push_str(&format!("✗ {e}")),
        }
        out
    }

    async fn connect_paste(&mut self, host: &dyn ToolHost, text: &str) -> String {
        let outcome = match super::wizard::parse_paste(text) {
            Ok(outcome) => outcome,
            Err(e) => return format!("✗ {e}"),
        };
        let entry = outcome.entry;
        let mut out = format!(
            "⚙ connection `{}` written to connections.json\n",
            entry.name
        );
        if !outcome.extracted.is_empty() {
            out.push_str("secret values extracted (never written, never echoed):\n");
            for line in &outcome.export_lines {
                out.push_str(&format!("  {line}\n"));
            }
        }
        for w in &outcome.warnings {
            out.push_str(&format!("({w})\n"));
        }
        // Literal secrets never hit disk — the entry only ever holds `${ENV:}`
        // references.
        self.connections.retain(|c| c.name != entry.name);
        self.connections.push(entry.clone());
        if let Err(e) = connections::save(&connections_path(&self.base_dir), &self.connections) {
            return format!("✗ connections.json not saved: {e}");
        }
        // If the env is ready, connect right away (one command does it);
        // otherwise tell the user the next step (≤2 commands in total).
        let refs = entry.env_refs();
        let missing: Vec<String> = refs
            .iter()
            .filter(|r| system_env(r).is_none())
            .cloned()
            .collect();
        if !missing.is_empty() {
            // The truth: a running phimint cannot see an `export` added
            // afterwards — env is read at startup. Fortunately the entry is
            // already saved, so the startup merge connects it after a restart
            // (still ≤2 commands in total).
            out.push_str(&format!(
                "next: export {} in the shell that launches phimint, then restart — this connection is saved and comes up on startup",
                missing.join(", "),
            ));
            return out;
        }
        match self.connect(host, &entry).await {
            Ok(count) => out.push_str(&connected_report(
                &format!("`{}`", entry.name),
                &entry.name,
                count,
            )),
            Err(e) => out.push_str(&format!("✗ {e}")),
        }
        out
    }

    // ── /tools ───────────────────────────────────────────────────────────

    /// The keys currently switched off (removed from the table, kept here).
    /// The panel needs this set to place a row in the STATE=`off` bucket.
    pub(crate) fn disabled_keys(&self) -> Vec<String> {
        self.disabled.keys().cloned().collect()
    }

    /// Tier display for one tool row (builtins are not in the ledger and
    /// show `-`).
    fn key_tier(&self, key: &str) -> String {
        match Source::of(key) {
            Source::Builtin => "-".to_string(),
            _ => tier_label(self.ledger.tier_of(key)).to_string(),
        }
    }

    /// `/tools` panel. The one-screen source/tier view is gone; the panel is
    /// now a read-only markdown table (source · mode · state · observability)
    /// rendered by the `tools_panel` module. This delegate keeps the
    /// historical entry point for callers that ask for the default
    /// (unfiltered) view.
    pub async fn render_tools_panel(&self, host: &dyn ToolHost) -> String {
        tools_panel::render(self, host, &tools_panel::ToolsView::default()).await
    }

    /// `/plugin list` (bare `/plugin` takes the same path): installed plugins
    /// overview — viewing / installing / uninstalling all close the loop in
    /// this namespace, no forcing the user to `/tools` just to look; per-tool
    /// toggles still belong to `/tools` (the footer points there — that panel
    /// manages tools from every source).
    pub async fn render_plugin_panel(&self, host: &dyn ToolHost) -> String {
        let installed: Vec<String> = self.registry_file.plugins.keys().cloned().collect();
        if installed.is_empty() {
            let usage = super::commands::usage_for("/plugin").unwrap_or_default();
            return format!(
                "no plugins installed yet — /plugin add <path|url> installs one\n\n{usage}"
            );
        }
        let registry = host.registry();
        let guard = registry.read().await;
        let live: Vec<String> = guard.metadatas().iter().map(|m| m.name.clone()).collect();
        drop(guard);

        let mut out = format!("plugins — {} installed\n", installed.len());
        for name in &installed {
            let prefix = format!("plugin.{name}.");
            let mut rows: Vec<(String, bool)> = live
                .iter()
                .filter(|k| k.starts_with(&prefix))
                .map(|k| (k.clone(), true))
                .collect();
            rows.extend(
                self.disabled
                    .keys()
                    .filter(|k| k.starts_with(&prefix))
                    .map(|k| (k.clone(), false)),
            );
            rows.sort();
            // Truth column: installed but not hooked into the table (load
            // failure / integrity disable) must be spoken out, not played dead.
            let group_tier = if rows.is_empty() {
                if self.plugins.contains_key(name.as_str()) {
                    "no live tools"
                } else {
                    "not loaded"
                }
                .to_string()
            } else {
                tier_label(self.ledger.tier_of(&rows[0].0)).to_string()
            };
            push_panel_group(
                &mut out,
                name, // group header = install name (the A the user sees; the A /plugin remove takes)
                &rows,
                &group_tier,
                &|key| self.key_tier(key),
            );
        }
        // The remove example follows the real name: name it outright with one
        // plugin, fall back to a placeholder only with several (the group
        // header is the name).
        let remove_example = if installed.len() == 1 {
            format!("/plugin remove {}", installed[0])
        } else {
            "/plugin remove <name>".to_string()
        };
        out.push_str(&format!(
            "add: /plugin add <path|url> · remove: {remove_example} · toggle: /tools on|off <key>"
        ));
        out
    }

    /// Per-tool toggle (takes effect immediately: off = unhook from the
    /// table, on = re-hook).
    async fn toggle_tool(&mut self, host: &dyn ToolHost, key: &str, on: bool) -> String {
        let registry = host.registry();
        if on {
            let Some(tool) = self.disabled.remove(key) else {
                return format!("`{key}` is not disabled");
            };
            registry.write().await.register_arc(tool);
            format!("✓ {key} on")
        } else {
            let mut guard = registry.write().await;
            let Some(tool) = guard.get(key) else {
                return format!("`{key}` not found in the tool table");
            };
            guard.remove(key);
            drop(guard);
            self.disabled.insert(key.to_string(), tool);
            format!("✓ {key} off (immediate — gone from the next turn)")
        }
    }

    /// `/tools remove <key>`: takes the form the panel shows
    /// (`script.deploy`; bare `deploy` resolves the same way — one entry, no
    /// ambiguity) → write back + unregister from the table + clean the ledger
    /// `script.{name}`.
    async fn remove_script_tool(&mut self, host: &dyn ToolHost, key: &str) -> String {
        let name = key.strip_prefix("script.").unwrap_or(key);
        if tools_json::remove_entry(&mut self.script_defs, name).is_err() {
            // Report truthfully: list the installed ones by the key form the
            // panel shows; no system-failure tone.
            let installed: Vec<String> = self
                .script_defs
                .iter()
                .map(|e| format!("script.{}", e.name))
                .collect();
            return if installed.is_empty() {
                format!("✗ `{key}` is not a global script tool — no script tools installed")
            } else {
                format!(
                    "✗ `{key}` is not a global script tool — installed: {}",
                    installed.join(", ")
                )
            };
        }
        if let Err(e) = tools_json::save(&tools_path(&self.base_dir), &self.script_defs) {
            return format!("✗ tools.json not saved: {e}");
        }
        let identity = format!("script.{name}");
        host.registry().write().await.remove(&identity);
        self.disabled.remove(&identity);
        self.ledger.remove_ledger_entry(&identity);
        format!("✓ tool `script.{name}` removed (tool table + tools.json + ledger)")
    }

    // ── agent-written tools (design: "human + agent-written (human-confirmed)") ──

    /// Agent-written tool: check the laws → **full confirmation** (always
    /// asks) → persist + register.
    ///
    /// Security baseline (SC7): before a human confirms the entry's full
    /// picture it is never executed and never allowed by default — the
    /// confirmation goes through [`Confirm`] ([`LiveApprovalGate::confirm_always`],
    /// ignores the tier), and the copy is `render_tool_entry_review`
    /// (name/description/full argv + absolute path/timeout/env references).
    ///
    /// Secret principle: `env` values accept only whole-value `${ENV:VAR}`
    /// references (`check_env_refs_only`); literals are refused.
    /// `registry` is the registry port (a Weak back-reference from the
    /// product tool `ToolRegister`; it does not go through [`ToolHost`] — this
    /// path never touches MCP).
    pub async fn add_tool_from_agent(
        &mut self,
        registry: &Arc<RwLock<ToolRegistry>>,
        confirm: &dyn Confirm,
        entry: ScriptToolEntry,
    ) -> String {
        // 1. Laws (name law + path law) — an invalid entry never reaches the
        //    confirmation dialog.
        if let Err(e) = entry.check_laws() {
            return format!("✗ tool `{}` rejected: {e}", entry.name);
        }
        // 1.5 Script file check (at install time; the same law as a missing
        //     plugin wasm file): hooking up a nonexistent script = broken the
        //     moment it's installed, and what the human sees in the
        //     confirmation dialog would be a false promise.
        if let Err(e) = (|| {
            let index = script_file_index(&entry.run)?;
            let require_executable = script_file_is_program(&entry.run)?;
            check_script_file_on_disk(Path::new(&entry.run[index]), require_executable)
        })() {
            return format!("✗ tool `{}` rejected: {e}", entry.name);
        }
        // 2. Secret principle (the agent side refuses any literal on sight;
        //    no guessing at which one is a token).
        if let Err(e) = check_env_refs_only(&entry.env) {
            return format!("✗ tool `{}` rejected: {e}", entry.name);
        }
        // 3. Duplicate name (same criterion as [`tools_json::insert`], cheap
        //    check first):
        //    - **same entry = idempotent retry**: the previous round may have
        //      been cancelled after persisting but before registering (tool
        //      timeout, Ctrl+C) — finish the persist/register and report
        //      success, without popping a second confirmation (the human
        //      already nodded at this full picture; asking again is noise);
        //    - **different entry = conflict**: spell out who holds the name
        //      and how to free it.
        if let Some(existing) = self.script_defs.iter().find(|e| e.name == entry.name) {
            if existing == &entry {
                let (identity, tool) =
                    match build_script_tool(entry.clone(), &self.workspace, system_env) {
                        Ok(built) => built,
                        Err(e) => return format!("✗ tool `{}` not added: {e}", entry.name),
                    };
                if let Err(e) = tools_json::save(&tools_path(&self.base_dir), &self.script_defs) {
                    return format!(
                        "✗ tools.json not saved: {e} (tool registered this session only)"
                    );
                }
                registry.write().await.register_arc(tool);
                return format!(
                    "✓ tool `{identity}` already mounted (identical entry — registered & callable now)"
                );
            }
            return format!(
                "✗ tool `{}` already exists as `script.{}` with a different entry — pick \
                 another name, or /tools remove `script.{}` first",
                entry.name, entry.name, entry.name
            );
        }
        // 4. Build before writing: `${ENV:}` pre-resolution failure (missing
        //    variable) → nothing persisted, nothing half-done.
        let (identity, tool) = match build_script_tool(entry.clone(), &self.workspace, system_env) {
            Ok(built) => built,
            Err(e) => return format!("✗ tool `{}` not added: {e}", entry.name),
        };
        // 5. Full-picture confirmation — only a human nod persists it (never
        //    allowed by default).
        let request = ApprovalRequest {
            title: format!("add tool `{identity}`"),
            message: render_tool_entry_review(&entry),
            action_key: None,
            risk_level: RiskLevel::Sensitive,
            raw: None,
            source: None,
        };
        match confirm.confirm(request).await {
            ApprovalDecision::Deny => {
                return format!(
                    "tool `{}` not added (declined — nothing written)",
                    entry.name
                );
            }
            ApprovalDecision::AllowOnce | ApprovalDecision::AllowAlways => {}
        }
        // 6. Persist + register (immediately callable).
        if let Err(e) = tools_json::insert(&mut self.script_defs, entry) {
            return format!("✗ {e}");
        }
        if let Err(e) = tools_json::save(&tools_path(&self.base_dir), &self.script_defs) {
            return format!("✗ tools.json not saved: {e} (tool registered this session only)");
        }
        registry.write().await.register_arc(tool);
        format!("✓ tool added as {identity} (tools.json + tool table — callable now)")
    }
}

/// `plugin add` source parsing: tilde expansion + `url#rev` → git rev; the
/// law capping the channels (path / git / archive) lives in the framework's
/// [`PluginSource::parse`].
pub fn parse_plugin_source(spec: &str) -> Result<PluginSource, String> {
    let expanded = match spec.strip_prefix("~/") {
        Some(rest) => match crate::paths::home_dir_opt() {
            Some(home) => home.join(rest).to_string_lossy().into_owned(),
            None => spec.to_string(),
        },
        None => spec.to_string(),
    };
    // `#rev` is only meaningful for the git channel (the framework parse
    // does not carry rev).
    if let Some((head, rev)) = expanded.split_once('#')
        && !rev.is_empty()
        && (head.ends_with(".git") || head.starts_with("git@"))
    {
        return match PluginSource::parse(head) {
            Ok(PluginSource::Git { url, .. }) => Ok(PluginSource::Git {
                url,
                rev: Some(rev.to_string()),
            }),
            Ok(other) => Ok(other),
            Err(e) => Err(e.to_string()),
        };
    }
    PluginSource::parse(&expanded).map_err(|e| e.to_string())
}

mod plugin_ops;
mod render;
use render::*;

pub(crate) mod tools_panel;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "state/commands_tests.rs"]
mod commands_tests;

#[cfg(test)]
#[path = "state/panel_tests.rs"]
mod panel_tests;
