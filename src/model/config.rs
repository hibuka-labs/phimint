//! Configuration for multi-model support.
//!
//! `ModelConfig` holds the configuration for model tiers and scene routing.
//! It supports loading from JSON config file, environment variables, and CLI arguments.
//!
//! # Configuration Format
//!
//! The JSON config supports flexible tier definitions:
//!
//! ## Simple (same provider):
//! ```json
//! {
//!   "base_url": "https://api.openai.com/v1",
//!   "api_key": "sk-xxx",
//!   "main": "gpt-5.4-mini",
//!   "lite": "gpt-4o-mini",
//!   "advanced": "o1-preview"
//! }
//! ```
//!
//! ## Full (different providers):
//! ```json
//! {
//!   "main": { "model": "gpt-5.4-mini", "base_url": "https://api.openai.com/v1", "api_key": "sk-openai" },
//!   "lite": { "model": "deepseek-chat", "base_url": "https://api.deepseek.com/v1", "api_key": "sk-deepseek" },
//!   "advanced": { "model": "claude-opus-4", "base_url": "https://api.anthropic.com", "api_key": "sk-ant" }
//! }
//! ```
//!
//! ## Mixed:
//! ```json
//! {
//!   "base_url": "https://api.openai.com/v1",
//!   "api_key": "sk-xxx",
//!   "main": "gpt-5.4-mini",
//!   "lite": "gpt-4o-mini",
//!   "advanced": { "model": "claude-opus-4", "base_url": "https://api.anthropic.com", "api_key": "sk-ant" }
//! }
//! ```
//!
//! ## Selection pointer (`model`):
//! ```json
//! {
//!   "base_url": "https://api.openai.com/v1",
//!   "api_key": "sk-xxx",
//!   "main": "gpt-5.4-mini",
//!   "model": "o1-preview"
//! }
//! ```
//! A `/model` pick writes only the top-level `model` key (same `TierConfig`
//! shape: bare name or full object). It selects the effective `main` without
//! touching the `main`/`lite`/`advanced` definitions; deleting it returns to
//! the configured `main`. Absent = follow the configuration (zero migration).

use std::collections::HashMap;
use std::path::PathBuf;

use phi_tui::popup_list::{PopupStyle, WidthSpec};
use serde::Deserialize;

use crate::agent::wrap_up::WrapUpWindow;

/// The resolved endpoint tuple for one model: `(model, base_url, api_key,
/// protocol)`. One spelling across the family — the resolver, the store's
/// tier table and persistence all talk in this shape. The `api_key` is the
/// CONFIGURED value: a whole-value `${ENV:VAR}` reference travels verbatim
/// (the config file's dotfiles-safe spelling) and is resolved only when a
/// provider is built — persistence must write the reference, never the
/// secret.
pub type EndpointTuple = (String, String, String, String);

/// Tier configuration - can be a simple model name or full config.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum TierConfig {
    /// Simple: just model name, inherits base_url/api_key/protocol from parent
    Simple(String),
    /// Full: has own model, base_url, api_key, protocol
    Full {
        model: String,
        #[serde(default)]
        base_url: Option<String>,
        #[serde(default)]
        api_key: Option<String>,
        #[serde(default)]
        protocol: Option<String>,
    },
}

impl TierConfig {
    /// Get the model name.
    pub fn model(&self) -> &str {
        match self {
            TierConfig::Simple(model) => model,
            TierConfig::Full { model, .. } => model,
        }
    }

    /// Resolve to (model, base_url, api_key, protocol) using defaults.
    ///
    /// The api_key is the CONFIGURED value, which may be a whole-value
    /// `${ENV:VAR}` reference — resolution happens at provider build (see
    /// [`expand_secret`] and `store::provider_for`), never here, so every
    /// consumer that saves or displays the tuple sees the reference and the
    /// secret never reaches disk.
    pub fn resolve(
        &self,
        default_url: &str,
        default_key: &str,
        default_protocol: &str,
    ) -> EndpointTuple {
        match self {
            TierConfig::Simple(model) => (
                model.clone(),
                default_url.to_string(),
                default_key.to_string(),
                default_protocol.to_string(),
            ),
            TierConfig::Full {
                model,
                base_url,
                api_key,
                protocol,
            } => {
                let url = base_url.clone().unwrap_or_else(|| default_url.to_string());
                let key = api_key.as_deref().unwrap_or(default_key).to_string();
                let proto = protocol
                    .clone()
                    .unwrap_or_else(|| default_protocol.to_string());
                (model.clone(), url, key, proto)
            }
        }
    }
}

/// Configuration for model tiers and routing.
#[derive(Debug, Clone, Deserialize)]
pub struct ModelConfig {
    /// Default base_url (tier can override)
    #[serde(default)]
    pub base_url: Option<String>,

    /// Default api_key (tier can override)
    #[serde(default)]
    pub api_key: Option<String>,

    /// Default protocol (tier can override)
    /// Values: openai, anthropic, deepseek, aliyun, moonshot, gemini, ollama
    #[serde(default)]
    pub protocol: Option<String>,

    /// Main tier (required)
    pub main: TierConfig,

    /// Lite tier (optional, falls back to main)
    #[serde(default)]
    pub lite: Option<TierConfig>,

    /// Advanced tier (optional, falls back to main)
    #[serde(default)]
    pub advanced: Option<TierConfig>,

    /// Selection pointer (`model` key): the switched-to model. `None` = no
    /// switch has been made and the configured `main` definition is the
    /// effective main. The three fields above are DEFINITIONS — a switch
    /// writes only this pointer, never a definition. Parse is lenient
    /// (`lenient_pointer`): a malformed value warns and reads as no pointer
    /// instead of failing the whole file.
    #[serde(default, deserialize_with = "lenient_pointer")]
    pub model: Option<TierConfig>,

    /// Scene-to-tier mapping overrides (optional)
    #[serde(default)]
    pub scene_tiers: Option<HashMap<String, String>>,

    /// Per-tier fallback chains: `fallback: { "main": [model-b, model-c] }`.
    /// Each entry is a model pointer — the `model` key's syntax — resolved
    /// like the pointer (own field → top-level default → configured `main`).
    /// Parse is lenient like the pointer (`model::fallback::lenient_fallback`):
    /// a malformed entry warns and is dropped instead of failing the file.
    /// The table is keyed by the tier that broke (see [`Self::fallback_chain`]).
    #[serde(default, deserialize_with = "crate::model::fallback::lenient_fallback")]
    pub fallback: Option<HashMap<String, Vec<TierConfig>>>,

    /// Update checker configuration (optional, defaults apply if absent).
    #[serde(default)]
    pub update: UpdateConfig,

    /// UI configuration (optional, defaults apply if absent).
    #[serde(default)]
    pub ui: UiConfig,

    /// CodeAct engine wiring (optional, defaults apply if absent — `mode`
    /// defaults to `tool`, today's shipped behavior).
    #[serde(default)]
    pub code_exec: CodeExecConfig,

    /// Agent-runtime tuning (optional, defaults apply if absent).
    #[serde(default)]
    pub agent: AgentConfig,
}

/// `agent` — product knobs for the agent runtime. Today it carries the
/// wrap-up nudge window and the LLM first-byte watchdog; a one-shot task
/// (benchmark / CI / scripted) spells the wrap-up off switch as `"off"` or
/// `0`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct AgentConfig {
    /// The wrap-up nudge window — a bare turn count or `off`. Absent → the
    /// middleware's measured default (20).
    #[serde(default)]
    pub wrap_up_nudge: Option<WrapUpWindow>,

    /// Removed 2026-12-10: `agent.tool_face.deny` is gone with the deny
    /// seam — the tool face is a profile now (`--profile face-lite` /
    /// `--profile <file>`). The field exists only to capture leftovers so
    /// [`Self::reject_removed_keys`] can fail startup: silently ignoring a
    /// leftover deny list would silently grow the face (the 2026-12-09
    /// incident class).
    #[serde(default)]
    pub tool_face: Option<serde_json::Value>,

    /// The LLM first-byte watchdog, in seconds: how long one request may
    /// wait for the provider's first byte before it is cut into a retryable
    /// error. Absent → the engine's shipped default (600). Raise it for
    /// providers whose healthy time-to-first-byte runs long (slow prefill,
    /// shared accounts); lower it only when a dead link must surface fast.
    #[serde(default)]
    pub llm_ttfb_timeout_secs: Option<u64>,

    /// System-prompt style selection (`agent.prompt_style`): which of the
    /// three prompt files this session runs on. Absent → auto: the effective
    /// main model name is matched against overrides, then patterns (Claude →
    /// principle, all other models → scaffold/Hermes). Balanced remains an
    /// explicit override. Chosen once at engine build; a mid-session `/model`
    /// pick keeps the prompt until the process restarts.
    #[serde(default)]
    pub prompt_style: Option<crate::agent::PromptStyleConfig>,

    /// The spiral throttle (2026-12-19 throttle work): burn-detection
    /// history rollback. Absent or `enabled: false` → the mechanism does
    /// not exist for this run.
    #[serde(default)]
    pub throttle: Option<ThrottleSettings>,
}

/// `agent.throttle` — the spiral-throttle knobs. Every field optional:
/// absent = the mechanism's default; the feature as a whole is off unless
/// `enabled` is true. The trigger gates (`trigger_model_patterns`) filter
/// which models the throttle may act on (e.g. `["*-flash-*"]`); callback
/// gates (`fire_gate`/`contract_for`) are code-level and not configurable
/// from JSON.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct ThrottleSettings {
    /// Master switch. Default off.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Thinking tokens per turn that count as "hot". Default 2000.
    #[serde(default)]
    pub burn_threshold: Option<u64>,
    /// A hot turn with zero tool calls fires immediately. Default true.
    #[serde(default)]
    pub empty_turn_fires: Option<bool>,
    /// Consecutive hot turns (clean window) before firing. Default 3.
    #[serde(default)]
    pub pre_write_consecutive_burns: Option<usize>,
    /// Hot turns to accumulate after a throttle before the next. Default 8.
    #[serde(default)]
    pub rearm_burn_count: Option<usize>,
    /// Rollback depth in logical turns. Default: all the way back.
    #[serde(default)]
    pub rollback_steps: Option<usize>,
    /// Contract injected with the rollback. Default: the generic contract.
    #[serde(default)]
    pub contract: Option<String>,
    /// Read-only tool names (unknown tools classify as write).
    #[serde(default)]
    pub read_only_tools: Option<Vec<String>>,
    /// Command prefixes that mark `execute_command` read-only.
    #[serde(default)]
    pub read_only_commands: Option<Vec<String>>,
    /// Side-effect tool names — once one runs, the guard is hands-off.
    #[serde(default)]
    pub write_tools: Option<Vec<String>>,
    /// Fire only for models matching these `*`-glob patterns; empty/absent
    /// = no model filter.
    #[serde(default)]
    pub trigger_model_patterns: Option<Vec<String>>,
    /// Optional cap on rollbacks per run. Default: no cap.
    #[serde(default)]
    pub max_rollbacks: Option<usize>,
}

impl AgentConfig {
    /// Startup check: configuration the product removed must fail loudly
    /// instead of being silently ignored (a silent ignore is a silently
    /// wrong tool face).
    pub fn reject_removed_keys(&self) -> anyhow::Result<()> {
        if self.tool_face.is_some() {
            anyhow::bail!(
                "`agent.tool_face` is no longer supported (removed 2026-12-10) — the tool \
                 face is a profile now: start with `--profile face-lite` (or \
                 `--profile <file.json>`) instead of `agent.tool_face.deny`"
            );
        }
        Ok(())
    }
}

impl ThrottleSettings {
    /// Product rule (2026-12-19): the spiral throttle defaults ON for the
    /// batch face (unattended long runs are the spiral habitat) and OFF for
    /// the shipped interactive face — but both faces are configurable: once
    /// the batch face proves out, `agent.throttle.enabled` turns the
    /// mechanism on for the product face too. Flash-only model gate and the
    /// generic contract are the defaults everywhere; `agent.throttle`
    /// overrides any single knob.
    pub fn for_face(batch_face: bool, over: Option<&Self>) -> Option<Self> {
        let o = over.cloned().unwrap_or_default();
        Some(Self {
            enabled: o.enabled.or(Some(batch_face)),
            burn_threshold: o.burn_threshold,
            empty_turn_fires: o.empty_turn_fires,
            pre_write_consecutive_burns: o.pre_write_consecutive_burns,
            rearm_burn_count: o.rearm_burn_count,
            rollback_steps: o.rollback_steps,
            contract: o.contract,
            read_only_tools: o.read_only_tools,
            read_only_commands: o.read_only_commands,
            write_tools: o.write_tools,
            trigger_model_patterns: o
                .trigger_model_patterns
                .or_else(|| Some(vec!["*flash*".to_string()])),
            max_rollbacks: o.max_rollbacks,
        })
    }
}

/// `code_exec` — the runtime switch for the code road (M3 T10d, disable
/// layer ③ on top of the `code-exec` compile feature).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct CodeExecConfig {
    /// Which road code work takes. Absent → [`CodeExecMode::Tool`].
    #[serde(default)]
    pub mode: CodeExecMode,
}

/// `code_exec.mode` — which road code work takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CodeExecMode {
    /// The `code_cell` tool on the tool-call road (shipped M2 behavior).
    #[default]
    Tool,
    /// The CodeAct action backend on text turns (M3 road): a code step is
    /// the model's action itself, not a tool call.
    Act,
    /// No code road: `code_cell` is not registered and text turns never
    /// reach a code backend.
    Off,
}

impl CodeExecMode {
    /// The road this binary can actually deliver (disable layer ②): without
    /// the `code-exec` compile feature there is no engine at all, so every
    /// mode resolves to [`CodeExecMode::Off`] — prompt and assembly agree.
    #[cfg(not(feature = "code-exec"))]
    pub fn resolved(self) -> Self {
        let _ = self;
        CodeExecMode::Off
    }

    /// With the engine compiled in, the config says what it says.
    #[cfg(feature = "code-exec")]
    pub fn resolved(self) -> Self {
        self
    }
}

/// UI configuration: the completion popup band, the tips line, and the exit
/// transcript replay.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct UiConfig {
    #[serde(default)]
    pub popup: PopupConfig,
    #[serde(default)]
    pub tips: TipsConfig,
    /// What the restored terminal keeps when phimint exits.
    #[serde(default)]
    pub exit_dump: ExitDumpMode,
    /// How a copy reaches the clipboard when the machine has no local one
    /// (headless box, SSH session).
    #[serde(default)]
    pub osc52: Osc52Mode,
}

/// `ui.osc52` — the terminal-clipboard fallback for copy.
///
/// `auto` (default) tries the local clipboard and falls back to the
/// terminal's own clipboard (OSC 52) only when there is no local one. `on`
/// always uses the terminal's; `off` never does. Some terminals disable
/// OSC 52 — `off` is the way out.
pub use phi_agent_tui::Osc52Mode;

/// `ui.exit_dump` — what the restored terminal shows after phimint quits.
///
/// phimint draws on the alternate screen, whose content the terminal discards
/// on exit, so "keep the record" is a replay printed to the primary screen
/// (see `phi_agent_tui::exit_dump`). The mode is the replay's completeness —
/// its vocabulary is the shell's; the config parsing that feeds it is product.
pub use phi_agent_tui::ExitDumpMode;

/// `ui.popup` — the `@`/`/` popup band. Missing fields take the widget defaults.
#[derive(Debug, Clone, Deserialize)]
pub struct PopupConfig {
    /// Draw a rounded border around the band.
    #[serde(default)]
    pub frame: bool,
    /// `"fill"` (match the composer width) or a column count.
    #[serde(default)]
    pub width: WidthConfig,
    /// Maximum rows shown.
    #[serde(default = "default_popup_height")]
    pub height: u16,
    /// Draw the dim rule under the rows.
    #[serde(default = "default_true")]
    pub separator: bool,
}

fn default_popup_height() -> u16 {
    PopupStyle::default().height
}

fn default_true() -> bool {
    true
}

impl Default for PopupConfig {
    fn default() -> Self {
        Self {
            frame: false,
            width: WidthConfig::default(),
            height: default_popup_height(),
            separator: true,
        }
    }
}

/// `"fill"` or a column count.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum WidthConfig {
    Fill(String),
    Fixed(u16),
}

impl Default for WidthConfig {
    fn default() -> Self {
        Self::Fill("fill".to_string())
    }
}

impl PopupConfig {
    /// Convert to the widget style, validating `width` and `height`.
    pub fn to_style(&self) -> Result<PopupStyle, ConfigError> {
        let width = match &self.width {
            WidthConfig::Fixed(n) => WidthSpec::Fixed(*n),
            WidthConfig::Fill(s) if s == "fill" => WidthSpec::Fill,
            WidthConfig::Fill(other) => {
                return Err(ConfigError::ParseError(format!(
                    "ui.popup.width must be \"fill\" or a column count, got {other:?}"
                )));
            }
        };
        // Reject rather than clamp, matching `width` above: `height: 0` means
        // "show no rows", which leaves the band as bare chrome (an empty border
        // box when `frame` is on). Silently reinterpreting it hides the mistake;
        // the widget floors its content at one row anyway, so this only makes
        // the config surface honest.
        if self.height == 0 {
            return Err(ConfigError::ParseError(
                "ui.popup.height must be at least 1, got 0".to_string(),
            ));
        }
        Ok(PopupStyle {
            frame: self.frame,
            width,
            height: self.height,
            separator: self.separator,
            ..PopupStyle::default()
        })
    }
}

/// `ui.tips` — the rotating tips line under the process status line.
#[derive(Debug, Clone, Deserialize)]
pub struct TipsConfig {
    /// Show the tips line at all.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Tips manifest endpoint URLs (tried in order, 3s timeout each).
    /// Each is a full URL to a tips JSON file.
    #[serde(default = "default_tips_endpoints")]
    pub endpoints: Vec<String>,
    /// Minimum seconds between cloud refresh attempts.
    #[serde(default = "default_tips_refresh_interval")]
    pub refresh_interval_secs: u64,
}

impl Default for TipsConfig {
    fn default() -> Self {
        Self {
            enabled: default_true(),
            endpoints: default_tips_endpoints(),
            refresh_interval_secs: default_tips_refresh_interval(),
        }
    }
}

fn default_tips_endpoints() -> Vec<String> {
    vec![
        // The tips content ships as a release asset, so the release URL is
        // the source of truth. Both mirrors serve it: the GitHub release
        // asset and the Gitee release-metadata branch (.json paths are not
        // subject to Gitee's 451 risk control).
        //
        // 2026-11-19: this list used to carry only the GitHub endpoint, and
        // both of them 404'd — no release ever published a tips.json, so the
        // cloud content source had never worked and the client silently
        // kept its built-in tips. The release pipeline now publishes the
        // asset (scripts/gen-manifest.py --tips-file), and the endpoints are
        // tried concurrently, so one unreachable mirror costs nothing.
        "https://github.com/hibuka-labs/phimint/releases/latest/download/tips.json".to_string(),
        "https://gitee.com/chenkangzeng_admin/phimint/raw/release-metadata/tips.json".to_string(),
    ]
}

fn default_tips_refresh_interval() -> u64 {
    86_400
}

/// Configuration for the update checker.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateConfig {
    /// Manifest endpoint URLs (tried in order, 3s timeout each).
    /// Each is a full URL to a manifest JSON file.
    #[serde(default = "default_endpoints")]
    pub endpoints: Vec<String>,

    /// Release channel: "stable" or "beta".
    #[serde(default = "default_channel")]
    pub channel: String,

    /// Whether to check for updates on startup.
    #[serde(default = "default_auto_check")]
    pub auto_check: bool,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            endpoints: default_endpoints(),
            channel: default_channel(),
            auto_check: default_auto_check(),
        }
    }
}

fn default_endpoints() -> Vec<String> {
    // The mirror catalogue owns the built-in pair: GitHub and Gitee, both
    // carrying their own asset URLs. The updater races them.
    crate::update::mirror::built_in_endpoints()
}

fn default_channel() -> String {
    "stable".to_string()
}

fn default_auto_check() -> bool {
    true
}

/// Lenient parse of the `model` selection pointer. The key is user-editable
/// and older files may carry anything there (before this key was activated it
/// was ignored), so a value that is not a [`TierConfig`] shape must never
/// brick startup: warn and read it as "no pointer". `null` reads as no
/// pointer without a warning.
fn lenient_pointer<'de, D>(deserializer: D) -> Result<Option<TierConfig>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    match serde_json::from_value::<TierConfig>(value) {
        Ok(pointer) => Ok(Some(pointer)),
        Err(err) => {
            tracing::warn!(
                "config `model` pointer is malformed ({err}); running without a pointer"
            );
            Ok(None)
        }
    }
}

/// Top-level config keys this version reads. Keep in sync with
/// [`ModelConfig`]'s fields — this list is what turns a dropped key into a
/// named one (see [`unknown_top_keys`]).
const KNOWN_TOP_KEYS: &[&str] = &[
    "base_url",
    "api_key",
    "protocol",
    "main",
    "lite",
    "advanced",
    "model",
    "scene_tiers",
    "fallback",
    "update",
    "ui",
    "code_exec",
    "agent",
];

/// Unknown top-level keys in a config document (empty when every key is
/// known or the document does not parse — a parse error is its own report).
/// serde drops unknown fields without a word, and a dropped key is
/// indistinguishable from an absent one: a tier written as `advance` then
/// reads as "not configured" and the `/model` shelf silently loses a model.
pub(crate) fn unknown_top_keys(content: &str) -> Vec<String> {
    let Ok(value) = json5::from_str::<serde_json::Value>(content) else {
        return Vec::new();
    };
    let Some(object) = value.as_object() else {
        return Vec::new();
    };
    object
        .keys()
        .filter(|key| !KNOWN_TOP_KEYS.contains(&key.as_str()))
        .cloned()
        .collect()
}

impl ModelConfig {
    /// Load configuration from a JSON file (supports JSON5 with comments).
    /// Unknown top-level keys survive the load as a warning, not silence —
    /// the typo's name (and the known keys) go to the provider log.
    pub fn from_file(path: &PathBuf) -> Result<Self, ConfigError> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| ConfigError::IoError(format!("Failed to read config file: {}", e)))?;
        let config: ModelConfig = json5::from_str(&content)
            .map_err(|e| ConfigError::ParseError(format!("Failed to parse config: {}", e)))?;
        for key in unknown_top_keys(&content) {
            tracing::warn!(
                "config: unknown key `{key}` is ignored (known top-level keys: {})",
                KNOWN_TOP_KEYS.join(", ")
            );
        }
        Ok(config)
    }

    /// The config file path, resolved the same way loading resolves it:
    /// `LLM_CONFIG` when it points at a real file, else the first existing
    /// default location. Shared by loading and `/model` persistence so a
    /// pick is always saved to the file the next boot will read.
    pub fn resolve_path() -> Option<PathBuf> {
        if let Ok(path) = std::env::var("LLM_CONFIG") {
            let path = PathBuf::from(path);
            if path.exists() {
                return Some(path);
            }
        }
        let home = crate::paths::home_dir_opt()?;
        [
            home.join(".phimint").join("config.json"),
            home.join(".config").join("phimint").join("config.json"),
        ]
        .into_iter()
        .find(|p| p.exists())
    }

    /// Load configuration from default locations.
    ///
    /// Checks in order (see [`Self::resolve_path`]):
    /// 1. LLM_CONFIG environment variable
    /// 2. ~/.phimint/config.json
    /// 3. ~/.config/phimint/config.json
    pub fn from_default_location() -> Result<Option<Self>, ConfigError> {
        match Self::resolve_path() {
            Some(path) => Ok(Some(Self::from_file(&path)?)),
            None => Ok(None),
        }
    }

    /// Get the resolved endpoint tuple for a tier — THE one resolution rule
    /// (there must never be a second: boot provider, store tier table and
    /// [`Self::validate`] all resolve through here). The effective `main` is
    /// the `model` pointer when set (a selection), else the configured
    /// `main`; `lite`/`advanced` use their own definition and fall back to
    /// the effective `main` when unconfigured (an unconfigured tier follows a
    /// switch).
    ///
    /// Endpoint fields inherit along one chain — the tier's own value when
    /// it has one, then the top-level default, then the **configured**
    /// `main`'s field (never the effective one: for the pointer arm that is
    /// the very tier being resolved, so anchoring there is circular). A
    /// name-only selection (`--model`, a `model` pointer) therefore keeps the
    /// configured main's endpoint instead of losing it — and a boot-refusing
    /// "base_url must be set at top level or in main tier" over a config that
    /// sets it in `main` can no longer happen (review findings
    /// p2/outside-voice#2 and p2/red-team#1).
    ///
    /// A field that IS set wins even when it is blank: `api_key: ""` is a
    /// deliberate blank pin (it is what the provider would be built from), so
    /// the chain must not rescue it from the level above — the same rule
    /// [`TierConfig::resolve`] applies.
    pub fn tier_config(&self, tier: &str) -> Option<EndpointTuple> {
        let effective_main = self.model.as_ref().unwrap_or(&self.main);
        let definition = match tier {
            "main" => Some(effective_main),
            "lite" | "advanced" => Some(self.tier_def(tier).unwrap_or(effective_main)),
            _ => None,
        }?;
        Some(self.resolve_with_anchor(definition))
    }

    /// Whether two endpoint URLs name the same endpoint for inheritance
    /// purposes: a trailing slash, host case or the scheme's default port is
    /// a spelling difference, not a foreign host (review findings
    /// fix-check#2, fix-check2#2 — the exact-string compare dropped the
    /// pinned key for `…/` spellings and 401-ed where the tier authenticated
    /// before). The path stays case-sensitive.
    fn same_endpoint(a: &str, b: &str) -> bool {
        fn norm(s: &str) -> String {
            let t = s.trim().trim_end_matches('/');
            // Split the authority (scheme://host[:port]) from the path; the
            // path keeps its case in every shape.
            let (head, path) = match t.find("://") {
                Some(i) => match t[i + 3..].find('/') {
                    Some(j) => (&t[..i + 3 + j], &t[i + 3 + j..]),
                    None => (t, ""),
                },
                None => match t.find('/') {
                    Some(j) => (&t[..j], &t[j..]),
                    None => (t, ""),
                },
            };
            let mut h = head.to_ascii_lowercase();
            let default_port = match h.split_once("://") {
                Some(("https", _)) => ":443",
                Some(("http", _)) => ":80",
                _ => "",
            };
            if !default_port.is_empty() && h.ends_with(default_port) {
                h.truncate(h.len() - default_port.len());
            }
            format!("{h}{path}")
        }
        norm(a) == norm(b)
    }

    /// Resolve one tier definition against the endpoint chain: the
    /// definition's own field when it has one → the top-level default → the
    /// configured `main`'s field. See [`Self::tier_config`].
    ///
    /// The anchor's pinned `api_key`/`protocol` belong to the anchor's
    /// *endpoint*: a tier that resolves onto a different `base_url` must never
    /// inherit them, or the main tier's credential travels to a third-party
    /// host and the wrong wire format speaks to it (review finding
    /// v11/adversarial-native#4). Key and protocol therefore ride the chain
    /// only when the resolved URL is the anchor's; otherwise they come from
    /// the tier or the top level alone.
    pub(crate) fn resolve_with_anchor(&self, tc: &TierConfig) -> EndpointTuple {
        // The anchor: the configured `main` resolved own → top-level.
        // `Self::resolve`'s two-layer form is exactly that.
        let anchor = self.main.resolve(
            self.base_url.as_deref().unwrap_or(""),
            self.api_key.as_deref().unwrap_or(""),
            self.protocol.as_deref().unwrap_or(""),
        );
        // Presence, not emptiness: a set-but-blank field is deliberate (a
        // blank pinned key is what the provider would be built from), so it
        // wins over the level above — the same rule `TierConfig::resolve`
        // applies to a tier's own fields.
        let chain = |own: &Option<String>, top: Option<&str>, anchored: &str| -> String {
            own.clone()
                .or_else(|| top.map(|s| s.to_string()))
                .unwrap_or_else(|| anchored.to_string())
        };
        let no_anchor = |own: &Option<String>, top: Option<&str>| -> String {
            own.clone()
                .or_else(|| top.map(|s| s.to_string()))
                .unwrap_or_default()
        };
        let top_url = self.base_url.as_deref();
        let top_key = self.api_key.as_deref();
        let top_proto = self.protocol.as_deref();
        let (model, url, own_key, own_proto) = match tc {
            TierConfig::Simple(model) => {
                (model.clone(), chain(&None, top_url, &anchor.1), None, None)
            }
            TierConfig::Full {
                model,
                base_url,
                api_key,
                protocol,
            } => (
                model.clone(),
                chain(base_url, top_url, &anchor.1),
                api_key.clone(),
                protocol.clone(),
            ),
        };
        let on_anchor = Self::same_endpoint(&url, &anchor.1);
        let key = if on_anchor {
            chain(&own_key, top_key, &anchor.2)
        } else {
            no_anchor(&own_key, top_key)
        };
        let proto = if on_anchor {
            chain(&own_proto, top_proto, &anchor.3)
        } else {
            no_anchor(&own_proto, top_proto)
        };
        (model, url, key, proto)
    }

    /// The tier's declaration as configured, no fallback: what the file SAYS
    /// (`main` always has one; `lite`/`advanced` only when configured). The
    /// picker's shelf and tier tags read declarations — a selection never
    /// moves a definition.
    pub fn tier_def(&self, tier: &str) -> Option<&TierConfig> {
        match tier {
            "main" => Some(&self.main),
            "lite" => self.lite.as_ref(),
            "advanced" => self.advanced.as_ref(),
            _ => None,
        }
    }

    /// The configured `main` definition resolved with the top-level defaults
    /// — the tuple「clear selection」rolls back to. The `model` pointer and
    /// `--model` are selections; this is the definition underneath them.
    pub fn configured_main(&self) -> EndpointTuple {
        self.main.resolve(
            self.base_url.as_deref().unwrap_or(""),
            self.api_key.as_deref().unwrap_or(""),
            self.protocol.as_deref().unwrap_or(""),
        )
    }

    /// Apply the CLI `--model` session override: it writes the `model`
    /// selection slot — the same slot a file pointer loads into, so the
    /// precedence CLI > pointer > configured `main` falls out of one rule.
    /// Session-scoped and never persisted: the file keeps its own pointer for
    /// the next boot. The configured `main` definition is NOT rewritten (the
    /// old behavior lost it for the session and dropped a picker row).
    pub fn apply_cli_model(&mut self, model: Option<&str>) {
        if let Some(model) = model {
            self.model = Some(TierConfig::Simple(model.to_string()));
        }
    }

    /// Get all configured tier names.
    pub fn tier_names(&self) -> Vec<&str> {
        let mut names = vec!["main"];
        if self.lite.is_some() {
            names.push("lite");
        }
        if self.advanced.is_some() {
            names.push("advanced");
        }
        names
    }

    /// Validate the configuration.
    pub fn validate(&self) -> Result<(), ConfigError> {
        // Validate main tier has a model
        if self.main.model().is_empty() {
            return Err(ConfigError::ValidationError(
                "main tier model cannot be empty".to_string(),
            ));
        }

        // Validate base_url is set (either at top level or in main tier)
        let (_, url, _, _) = self.tier_config("main").unwrap();
        if url.is_empty() {
            return Err(ConfigError::ValidationError(
                "base_url must be set at top level or in main tier".to_string(),
            ));
        }

        // Secret references must resolve at boot: a whole-value `${ENV:VAR}`
        // api_key whose variable is unset names itself here instead of
        // failing at auth time. The file itself never holds the secret (it
        // is safe in a dotfiles repo) — resolution happens at use.
        let tier_keys = [
            Some(&self.main),
            self.lite.as_ref(),
            self.advanced.as_ref(),
            self.model.as_ref(),
        ]
        .into_iter()
        .flatten()
        .filter_map(|tier| match tier {
            TierConfig::Full { api_key, .. } => api_key.as_deref(),
            TierConfig::Simple(_) => None,
        });
        for raw in self.api_key.as_deref().into_iter().chain(tier_keys) {
            if let Some(name) = env_ref(raw)
                && std::env::var(name).is_err()
            {
                return Err(ConfigError::ValidationError(format!(
                    "api_key references ${{ENV:{name}}} but the environment variable \
                     {name} is not set — run `{}`",
                    set_command(name)
                )));
            }
        }

        Ok(())
    }
}

/// The variable name of a whole-value `${ENV:VAR}` secret reference — the
/// same whole-value rule `ToolRegister` enforces. A partial form
/// ("sk-${ENV:X}") is a literal, not a reference.
pub(crate) fn env_ref(raw: &str) -> Option<&str> {
    let inner = raw.strip_prefix("${ENV:")?.strip_suffix('}')?;
    if inner.is_empty() || inner.contains(['{', '}', '$']) {
        None
    } else {
        Some(inner)
    }
}

/// The one command that puts `name` into the environment, in the platform's
/// spelling (persisted — `setx` / a shell-profile line — so the next start's
/// boot check sees it too). Both the boot error and the preset setup note
/// quote THIS, never a hand-typed variant.
pub(crate) fn set_command(name: &str) -> String {
    if cfg!(windows) {
        format!("setx {name} <your key>")
    } else {
        format!("export {name}=<your key>")
    }
}

/// Resolve a config secret at use: a whole-value `${ENV:VAR}` reference
/// reads the environment, anything else is already the value. The config
/// file never holds the secret itself — only the reference — so it can
/// live in a dotfiles repo. The "use" is the provider build (`store::create_provider`,
/// the boot provider): tuples and persistence keep the reference verbatim.
/// An unset variable keeps the reference verbatim; `validate` names it at
/// boot.
pub fn expand_secret(raw: &str) -> String {
    match env_ref(raw) {
        Some(name) => std::env::var(name).unwrap_or_else(|_| raw.to_string()),
        None => raw.to_string(),
    }
}

/// CLI arguments for model configuration.
#[derive(Debug, Clone, Default)]
pub struct CliModelArgs {
    /// Main model
    pub model: Option<String>,
    /// Lite model
    pub lite_model: Option<String>,
    /// Advanced model
    pub advanced_model: Option<String>,
    /// API base URL
    pub base_url: Option<String>,
    /// API key
    pub api_key: Option<String>,
}

/// Configuration error types.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("IO error: {0}")]
    IoError(String),

    #[error("Parse error: {0}")]
    ParseError(String),

    #[error("Validation error: {0}")]
    ValidationError(String),
}

#[cfg(test)]
mod tests;
