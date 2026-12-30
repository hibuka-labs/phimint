//! Tool-face profiles: which tools ride the wire at init, which are
//! named-only, and which mount themselves on events — one declarative JSON
//! per face, compiled into the binary (`include_str!`, parse cost is
//! microseconds). See `docs/superpowers/specs/2026-12-10-tool-face-profiles-design.md`.
//!
//! Two faces ship: `face-default` is the product face (7 resident / 7
//! named-only / 3 event-mounted), and `face-lite` is the unattended batch
//! face (6/7/3, wrap-up nudge off, the default catalog minus `AskUser`),
//! replacing the SWE harness's
//! `agent.tool_face.deny` long list). A face file may also be loaded from
//! disk for debugging (`--profile <path>`).
//!
//! Startup validation is loud on purpose (the `tool_face.deny` lesson —
//! a silently ignored key is a silently grown face): unknown names,
//! overlapping buckets, unreachable triggered tools and malformed trigger
//! rows all refuse to start. Mounting semantics (方案 A: mount after a
//! successful call; closed-set lifecycle events wired by config) live in
//! `crate::agent::trigger`; the mount *lifecycle* (rotation reset, idle
//! decay, open-handle exemptions) is code, not config.
//!
//! Known limitation (swept by `tests/tool_face.rs`, not prevented here): a
//! *trigger-bucket* tool's own description may still name an absent tool
//! (e.g. `Notes` teaches its own actions) — those mount on events and
//! their prose lives with the tool impl, outside the face seam.

mod validate;

use std::sync::{Arc, OnceLock};

use anyhow::{Result, bail};
use serde_json::Value;
use tokio::sync::RwLock;

use crate::agent::wrap_up::WrapUpWindow;

/// Every tool name phimint can put on a face — the universe a profile may
/// name (validation rule 1). The withdrawn tools (`browser_*`, `canvas_*`)
/// are deliberately absent: a profile can never bring them back. The list
/// is the decision record of what exists, the buckets decide visibility.
pub const KNOWN_TOOLS: &[&str] = &[
    // resident face
    "ToolSearch",
    "AskUser",
    "Skill",
    "UpdatePlan",
    "Read",
    "Edit",
    "ListFiles",
    "Shell",
    "Cell",
    "Agent",
    "RepoMap",
    // named-only (deferred) family
    "ViewImage",
    "ToolRegister",
    "Memory",
    "WebFetch",
    // event-mounted (triggered) family
    // (write_file / search / verify withdrawn 2026-12-20 — no name may
    // resurrect them; the four organs absorbed their capabilities.
    // CurrentModel and Diagnostics withdrawn 2026-12-21: model identity is
    // stamped directly, and code checks are an internal push layer.
    // Task / TaskOutput / TaskCancel withdrawn 2026-12-30: the task concept
    // is the user's, not the agent's — Shell carries pid/output handles.)
    "History",
    "Notes",
];

/// Embedded profiles: name -> JSON text. `--profile <name>` matches here
/// first; anything else is a filesystem path.
pub const EMBEDDED: &[(&str, &str)] = &[
    ("face-default", include_str!("face-default.json")),
    ("face-lite", include_str!("face-lite.json")),
];

/// Which bucket a face member sits in (validation rule 2 keeps the three
/// disjoint).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    Resident,
    Deferred,
    Triggered,
}

/// A named-only roster entry: the name plus the capability line the roster
/// groups it under (`deferred.rs` renders the grouping).
#[derive(Debug, Clone)]
pub struct DeferredEntry {
    pub name: String,
    pub capability: String,
}

/// The closed-set lifecycle events (tool-face-profiles-design: code emits
/// the event, the profile wires what it mounts). Open-ended event sources
/// (file watch, PR events, …) do not exist — add the emission in
/// `trigger.rs` first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    WindowRotation,
}

/// One trigger row.
#[derive(Debug, Clone)]
pub enum TriggerRow {
    /// `{"tool": X, "when": {param: bool}?, "mount": [...]}` — the open
    /// set: mounting after a successful call of `tool`, `when` a boolean
    /// equality match on its arguments (missing argument reads `false`).
    Tool {
        tool: String,
        when: Vec<(String, bool)>,
        mount: Vec<String>,
    },
    /// `{"on": "window_rotation", "mount": [...]}` — the closed set.
    Event { on: EventKind, mount: Vec<String> },
}

impl TriggerRow {
    /// The names this row mounts.
    pub fn mounts(&self) -> &[String] {
        match self {
            Self::Tool { mount, .. } | Self::Event { mount, .. } => mount,
        }
    }
}

/// Behavior overrides (`behavior` in the profile). The keys are the same
/// as `config.json`'s `agent.*`; a declared key overrides the file
/// (decision 6: CLI > profile > config.json). Unknown keys fail startup.
#[derive(Debug, Clone, Default)]
pub struct Behavior {
    pub wrap_up_nudge: Option<WrapUpWindow>,
    pub llm_ttfb_timeout_secs: Option<u64>,
}

/// One parsed, validated tool face. Bucket vectors keep declaration order —
/// the JSON is the decision record, order included.
#[derive(Debug, Clone)]
pub struct FaceProfile {
    name: String,
    resident: Vec<String>,
    deferred: Vec<DeferredEntry>,
    triggered: Vec<String>,
    triggers: Vec<TriggerRow>,
    behavior: Behavior,
}

impl FaceProfile {
    /// Parse and validate one profile JSON. `source` (an embedded name or
    /// a file path) labels every error so a startup failure names the file
    /// and the field.
    pub fn parse(source: &str, text: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(text)
            .map_err(|e| anyhow::anyhow!("{source}: not valid JSON: {e}"))?;
        Self::from_value(source, &value)
    }

    /// The typed parse of a profile document (shape errors name their
    /// field path; the cross-field rules run in
    /// [`ModelConfig::validate`](crate::model::config::ModelConfig::validate)).
    pub fn from_value(source: &str, v: &Value) -> Result<Self> {
        let obj = v
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("{source}: expected a JSON object"))?;
        reject_unknown(source, "", obj, &["name", "tools", "triggers", "behavior"])?;

        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("{source}: name: expected a string"))?
            .to_string();

        let tools = obj
            .get("tools")
            .and_then(Value::as_object)
            .ok_or_else(|| anyhow::anyhow!("{source}: tools: expected an object"))?;
        reject_unknown(
            source,
            "tools",
            tools,
            &["resident", "deferred", "triggered"],
        )?;

        let resident = match tools.get("resident") {
            Some(Value::Array(items)) => parse_name_list(source, "tools.resident", items)?,
            _ => bail!("{source}: tools.resident: expected an array of tool names"),
        };
        let deferred = match tools.get("deferred") {
            Some(Value::Array(items)) => parse_deferred(source, items)?,
            _ => bail!("{source}: tools.deferred: expected an array of {{name, capability}}"),
        };
        let triggered = match tools.get("triggered") {
            Some(Value::Array(items)) => parse_name_list(source, "tools.triggered", items)?,
            _ => bail!("{source}: tools.triggered: expected an array of tool names"),
        };

        let triggers = match obj.get("triggers") {
            None => Vec::new(),
            Some(Value::Array(rows)) => {
                let mut out = Vec::new();
                for (i, row) in rows.iter().enumerate() {
                    out.push(parse_row(source, i, row)?);
                }
                out
            }
            Some(_) => bail!("{source}: triggers: expected an array of trigger rows"),
        };

        let behavior = match obj.get("behavior") {
            None => Behavior::default(),
            Some(v) => parse_behavior(source, v)?,
        };

        let profile = Self {
            name,
            resident: resident.into_iter().map(str::to_string).collect(),
            deferred,
            triggered: triggered.into_iter().map(str::to_string).collect(),
            triggers,
            behavior,
        };
        validate::check(source, &profile)?;
        Ok(profile)
    }

    /// `--profile <名字|路径>`: an exact embedded name loads from the
    /// binary; anything else is a filesystem path (a file literally named
    /// `face-lite` needs the `./face-lite` spelling).
    pub fn load(spec: &str) -> Result<Arc<Self>> {
        for (name, text) in EMBEDDED {
            if spec == *name {
                return Ok(Arc::new(Self::parse(name, text)?));
            }
        }
        let text = std::fs::read_to_string(spec)
            .map_err(|e| anyhow::anyhow!("profile file `{spec}`: {e}"))?;
        Ok(Arc::new(Self::parse(spec, &text)?))
    }

    /// The shipped face (cached — the parse is cheap, the cache is for
    /// identity: every caller shares one instance).
    pub fn face_default() -> Arc<Self> {
        static DEFAULT: OnceLock<Arc<FaceProfile>> = OnceLock::new();
        DEFAULT
            .get_or_init(|| Self::load("face-default").expect("embedded face-default must parse"))
            .clone()
    }

    /// The unattended batch face (see [`Self::face_default`]).
    pub fn face_lite() -> Arc<Self> {
        static LITE: OnceLock<Arc<FaceProfile>> = OnceLock::new();
        LITE.get_or_init(|| Self::load("face-lite").expect("embedded face-lite must parse"))
            .clone()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn resident(&self) -> impl Iterator<Item = &str> {
        self.resident.iter().map(String::as_str)
    }

    pub fn deferred(&self) -> &[DeferredEntry] {
        &self.deferred
    }

    pub fn triggered(&self) -> impl Iterator<Item = &str> {
        self.triggered.iter().map(String::as_str)
    }

    pub fn triggers(&self) -> &[TriggerRow] {
        &self.triggers
    }

    pub fn behavior(&self) -> &Behavior {
        &self.behavior
    }

    /// Is this name on the face (any bucket)?
    pub fn has(&self, name: &str) -> bool {
        self.bucket(name).is_some()
    }

    /// Which bucket this name sits in, if any.
    pub fn bucket(&self, name: &str) -> Option<Bucket> {
        if self.resident.iter().any(|n| n == name) {
            return Some(Bucket::Resident);
        }
        if self.deferred.iter().any(|e| e.name == name) {
            return Some(Bucket::Deferred);
        }
        if self.triggered.iter().any(|n| n == name) {
            return Some(Bucket::Triggered);
        }
        None
    }

    // ── Teach-face predicates (the former FaceDeny conditions, presence
    //    based; each doc line carries the deny-era semantics it maps) ──

    /// The memory block is one face — tool and guidance move together.
    /// Present -> on.
    pub fn memory_off(&self) -> bool {
        !self.has("Memory")
    }

    /// The sub-agent family's prompt lines track its entry point: without
    /// `Agent` there are no briefs and no reports to wait on.
    pub fn subagents_off(&self) -> bool {
        !self.has("Agent")
    }

    /// The named-only roster's opener: without `ToolSearch` the roster
    /// names nothing it cannot open.
    pub fn opener_on(&self) -> bool {
        self.has("ToolSearch")
    }

    // ── Trigger queries (方案 A + the closed event set) ────────────────

    /// What a successful call of `tool` mounts: the matching tool rows'
    /// mounts, deduped, in row order. A row matches when every declared
    /// `when` condition holds — boolean equality only, a missing argument
    /// reads `false` (the old `is_pty` semantics, generalized).
    pub fn mounts_for_call(&self, tool: &str, args: &Value) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for row in &self.triggers {
            let TriggerRow::Tool {
                tool: row_tool,
                when,
                mount,
            } = row
            else {
                continue;
            };
            if row_tool != tool {
                continue;
            }
            let hit = when.iter().all(|(k, expected)| {
                args.get(k).and_then(Value::as_bool).unwrap_or(false) == *expected
            });
            if hit {
                push_new(&mut out, mount);
            }
        }
        out
    }

    /// What a lifecycle event mounts (the code emits, this wires).
    pub fn mounts_for_event(&self, on: EventKind) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for row in &self.triggers {
            let TriggerRow::Event { on: row_on, mount } = row else {
                continue;
            };
            if *row_on == on {
                push_new(&mut out, mount);
            }
        }
        out
    }

    // ── Post-build enforcement ─────────────────────────────────────────

    /// A copy of this face without `name` — the `--no-ask-user` seam (a run
    /// that must never stall on a human picker strips `AskUser` from
    /// whatever face it loaded). The name leaves every bucket and every
    /// trigger row's mount list, so registration, prompt teaching and the
    /// roster all see a face that never carried it; a trigger row left with
    /// no mounts goes with it. Removal cannot violate the validation rules
    /// (they constrain presence, not absence), so the copy is not
    /// re-validated.
    pub fn without_tool(&self, name: &str) -> Self {
        let mut face = self.clone();
        face.resident.retain(|n| n != name);
        face.deferred.retain(|e| e.name != name);
        face.triggered.retain(|n| n != name);
        face.triggers.retain_mut(|row| {
            let mounts = match row {
                TriggerRow::Tool { mount, .. } | TriggerRow::Event { mount, .. } => mount,
            };
            mounts.retain(|n| n != name);
            !mounts.is_empty()
        });
        face
    }

    /// "profile 含则注册" 的兜底：trim the registry to this face.
    /// phi-agent's base builder registers `UpdatePlan` and `ViewImage`
    /// unconditionally inside `PhiAgent::build` (no opt-out), so a name
    /// the profile does not declare is removed here after the build — the
    /// old `FaceDeny::purge` inverted (it removed what the deny list
    /// named; this removes what the profile does NOT name). Also sweeps
    /// `ToolSearch`'s openable-definition catalog: a name that is gone is
    /// gone everywhere.
    pub async fn trim_to_face(&self, registry: &Arc<RwLock<phi_agent::ToolRegistry>>) {
        let mut removed = Vec::new();
        {
            let mut guard = registry.write().await;
            for name in KNOWN_TOOLS {
                if self.has(name) {
                    continue;
                }
                if guard.get(name).is_some() {
                    guard.remove(name);
                    removed.push(*name);
                }
            }
        }
        {
            let catalog = registry.read().await.tool_defs();
            let mut guard = catalog.write().expect("tool-defs lock poisoned");
            for name in KNOWN_TOOLS {
                if !self.has(name) {
                    guard.remove(*name);
                }
            }
        }
        if !removed.is_empty() {
            tracing::info!(
                face = %self.name,
                tools = %removed.join(", "),
                "tool-face profile: trimmed non-face tools from the wire"
            );
        }
    }
}

/// Union helper: push `names` onto `out`, skipping repeats.
fn push_new<'a>(out: &mut Vec<&'a str>, names: &'a [String]) {
    for name in names {
        if !out.contains(&name.as_str()) {
            out.push(name);
        }
    }
}

fn parse_name_list<'a>(source: &str, path: &str, items: &'a [Value]) -> Result<Vec<&'a str>> {
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let name = item
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("{source}: {path}[{i}]: expected a tool name string"))?;
        out.push(name);
    }
    Ok(out)
}

fn parse_deferred(source: &str, items: &[Value]) -> Result<Vec<DeferredEntry>> {
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("{source}: tools.deferred[{i}]: expected an object"))?;
        reject_unknown(
            source,
            &format!("tools.deferred[{i}]"),
            obj,
            &["name", "capability"],
        )?;
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                anyhow::anyhow!("{source}: tools.deferred[{i}].name: expected a string")
            })?
            .to_string();
        let capability = obj
            .get("capability")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                anyhow::anyhow!("{source}: tools.deferred[{i}].capability: expected a string")
            })?
            .to_string();
        out.push(DeferredEntry { name, capability });
    }
    Ok(out)
}

fn parse_row(source: &str, i: usize, row: &Value) -> Result<TriggerRow> {
    let path = format!("triggers[{i}]");
    let obj = row
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("{source}: {path}: expected an object"))?;
    let tool = obj.get("tool");
    let on = obj.get("on");
    match (tool, on) {
        (Some(_), Some(_)) => {
            bail!("{source}: {path}: `tool` and `on` are mutually exclusive")
        }
        (None, None) => bail!("{source}: {path}: needs one of `tool` or `on`"),
        (Some(tool), None) => {
            reject_unknown(source, &path, obj, &["tool", "when", "mount"])?;
            let tool = tool
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("{source}: {path}.tool: expected a string"))?
                .to_string();
            let when = match obj.get("when") {
                None => Vec::new(),
                Some(v) => parse_when(source, &path, v)?,
            };
            Ok(TriggerRow::Tool {
                tool,
                when,
                mount: parse_mount(source, &path, obj)?,
            })
        }
        (None, Some(on)) => {
            reject_unknown(source, &path, obj, &["on", "mount"])?;
            if let Some(when) = obj.get("when") {
                bail!("{source}: {path}: `when` is only meaningful on a `tool` row, got {when}");
            }
            let on = match on.as_str() {
                Some("window_rotation") => EventKind::WindowRotation,
                other => bail!("{source}: {path}.on: expected `window_rotation`, got {other:?}"),
            };
            Ok(TriggerRow::Event {
                on,
                mount: parse_mount(source, &path, obj)?,
            })
        }
    }
}

fn parse_when(source: &str, path: &str, v: &Value) -> Result<Vec<(String, bool)>> {
    let obj = v
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("{source}: {path}.when: expected {{参数名: bool}}"))?;
    let mut out = Vec::new();
    for (k, val) in obj {
        let b = val.as_bool().ok_or_else(|| {
            anyhow::anyhow!(
                "{source}: {path}.when.{k}: only boolean equality is supported, got {val}"
            )
        })?;
        out.push((k.clone(), b));
    }
    Ok(out)
}

fn parse_mount(
    source: &str,
    path: &str,
    obj: &serde_json::Map<String, Value>,
) -> Result<Vec<String>> {
    match obj.get("mount") {
        Some(Value::Array(items)) if !items.is_empty() => {
            let mut out = Vec::new();
            for (j, item) in items.iter().enumerate() {
                let name = item.as_str().ok_or_else(|| {
                    anyhow::anyhow!("{source}: {path}.mount[{j}]: expected a tool name string")
                })?;
                out.push(name.to_string());
            }
            Ok(out)
        }
        Some(Value::Array(_)) => bail!("{source}: {path}.mount: must name at least one tool"),
        _ => bail!("{source}: {path}.mount: expected a non-empty array of tool names"),
    }
}

fn parse_behavior(source: &str, v: &Value) -> Result<Behavior> {
    let obj = v
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("{source}: behavior: expected an object"))?;
    reject_unknown(
        source,
        "behavior",
        obj,
        &["wrap_up_nudge", "llm_ttfb_timeout_secs"],
    )?;
    let mut behavior = Behavior::default();
    if let Some(v) = obj.get("wrap_up_nudge") {
        behavior.wrap_up_nudge = Some(serde_json::from_value(v.clone()).map_err(|e| {
            anyhow::anyhow!("{source}: behavior.wrap_up_nudge: expected a turn count or `off`: {e}")
        })?);
    }
    if let Some(v) = obj.get("llm_ttfb_timeout_secs") {
        behavior.llm_ttfb_timeout_secs = Some(v.as_u64().ok_or_else(|| {
            anyhow::anyhow!(
                "{source}: behavior.llm_ttfb_timeout_secs: expected a number of seconds"
            )
        })?);
    }
    Ok(behavior)
}

/// Shape legality includes key spelling: a typo'd key must not silently
/// vanish (the `tool_face.deny` lesson at field granularity).
fn reject_unknown(
    source: &str,
    path: &str,
    obj: &serde_json::Map<String, Value>,
    allowed: &[&str],
) -> Result<()> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            let at = if path.is_empty() {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            bail!(
                "{source}: {at}: unknown key (allowed: {})",
                allowed.join(", ")
            );
        }
    }
    Ok(())
}
