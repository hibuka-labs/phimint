//! The `/tools` observability panel: one read-only markdown table answering
//! what tools exist, where they come from, how their face declares them,
//! whether they are callable *right now*, and how much they have been used.
//!
//! Design: `docs/superpowers/specs/2026-12-13-tool-observability-design.md`.
//!
//! Three orthogonal axes plus the observability columns:
//! - **SOURCE** — [`super::Source`] (builtin / mcp.* / script.* / plugin.* /
//!   `⚠ unknown`). `unknown` is the truthful anchor: a bare name that is not
//!   in the compile-time [`KNOWN_TOOLS`](crate::agent::faces::KNOWN_TOOLS)
//!   array is not a builtin, whatever a config file claims.
//! - **MODE** — the face declaration
//!   ([`FaceProfile::bucket`](crate::agent::faces::FaceProfile::bucket)):
//!   `resident` / `on demand` / `triggered`. External tools are `Direct`, so
//!   they read `resident`.
//! - **STATE** — what the engine will put on the wire this turn: `off`
//!   (removed from the registry), `live` (`Direct`, or an activated
//!   `Deferred`), `dormant` (a `Deferred`/`Hidden` tool in the registry that
//!   is not on the wire). STATE must agree with `definitions_filtered` —
//!   "can the model call it", not "is it registered".
//!
//! Rendering is markdown source; the TUI's table renderer draws the box. We
//! never hand-align spaces (a 7-column table is 86–88 cols raw and shreds on
//! an 80-col terminal).
//!
//! **Lock discipline:** the registry read lock is held only while cloning the
//! facts we need (`metadatas`, exposure per name). Everything that can block
//! — `should_activate`, metrics IO, rendering — happens after the guard drops.

use std::collections::{HashMap, HashSet};

use phi_agent::ToolExposure;

use super::{ExternalState, Source, ToolHost};

/// Hard threshold: at or below this many (filtered) rows the panel prints
/// them all and says **nothing** about paging. Above it, a footer appears.
/// 60 ≈ two-and-a-half 24-row terminal screens.
pub const PAGE_SIZE: usize = 60;

/// One filter predicate. Free-form source prefixes are carried as `Source`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolsFilter {
    /// No filter — the whole face.
    None,
    Live,
    Dormant,
    Off,
    Resident,
    OnDemand,
    Triggered,
    /// `CALLS == 0` (on the wire, never called).
    Never,
    /// At least one turn recorded a tool failure while this tool was used —
    /// an approximation (see the module note on FAIL).
    Failing,
    /// `SOURCE == unknown`.
    Unknown,
    /// Match a source/name prefix (`/tools mcp.notion`, `/tools script.`).
    Prefix(String),
}

/// What a single `/tools …` invocation asked for. `Default` is the bare
/// `/tools`: no filter, first page, paged past the threshold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolsView {
    pub filter: ToolsFilter,
    /// 1-based page. Ignored when `all` is set.
    pub page: usize,
    /// `/tools all`: print everything, no paging.
    pub all: bool,
}

impl Default for ToolsView {
    fn default() -> Self {
        Self {
            filter: ToolsFilter::None,
            page: 1,
            all: false,
        }
    }
}

/// One table row, fully resolved (no locks held).
struct Row {
    name: String,
    source: String,
    mode: &'static str,
    state: &'static str,
    /// `Some(n)` when metrics loaded; `None` means the data was unavailable
    /// (rendered `-`).
    calls: Option<u32>,
    /// Whether any turn linked this tool to a failure (drives the `failing`
    /// filter only — the FAIL column is always `-`).
    failed: bool,
    /// The `LAST USED` cell.
    last_used: String,
}

impl Row {
    fn state_word(&self) -> &str {
        self.state
    }
    fn mode_word(&self) -> &str {
        self.mode
    }
}

/// Render the panel for `view`. See the module docs for the axes.
pub(crate) async fn render(state: &ExternalState, host: &dyn ToolHost, view: &ToolsView) -> String {
    // ── Collect under the read lock (clone only) ─────────────────────────
    let registry = host.registry();
    let (mut names, exposure) = {
        let guard = registry.read().await;
        let mut names: Vec<String> = guard.metadatas().iter().map(|m| m.name.clone()).collect();
        names.sort();
        let mut exposure: HashMap<String, ToolExposure> = HashMap::new();
        for name in &names {
            if let Some(tool) = guard.get(name) {
                exposure.insert(name.clone(), tool.exposure());
            }
        }
        (names, exposure)
    };
    let mut disabled: Vec<String> = state.disabled_keys();
    disabled.sort();
    // Lock dropped here — nothing below touches the registry.

    // ── Face facts (live; never cached) ─────────────────────────────────
    let face = host.face_state();
    let profile = face.profile();
    let activation = face.activation();
    let seen = face.seen_snapshot();
    let now = face.turn();

    // ── Metrics (free real data; degrade to `-` when absent) ────────────
    let metrics = host
        .session_dir()
        .and_then(|dir| phi_telemetry::try_load_metrics(&dir));
    let breakdown: Option<HashMap<String, u32>> =
        metrics.as_ref().map(|m| m.tool_breakdown.clone());
    let failed_tools = failed_tool_set(metrics.as_ref());

    // ── Build rows ──────────────────────────────────────────────────────
    let mut rows: Vec<Row> = Vec::with_capacity(names.len() + disabled.len());
    for name in names.drain(..) {
        let is_off = false; // present in the registry
        rows.push(build_row(
            name,
            is_off,
            &exposure,
            &profile,
            activation,
            &seen,
            now,
            &breakdown,
            &failed_tools,
        ));
    }
    for name in disabled.drain(..) {
        // Off tools are not in the registry; STATE is `off` regardless.
        rows.push(build_row(
            name,
            true,
            &exposure,
            &profile,
            activation,
            &seen,
            now,
            &breakdown,
            &failed_tools,
        ));
    }

    // ── Full-set counts (always the whole face, never the page) ─────────
    let total = rows.len();
    let live = rows.iter().filter(|r| r.state == "live").count();
    let dormant = rows.iter().filter(|r| r.state == "dormant").count();
    let off = rows.iter().filter(|r| r.state == "off").count();

    // ── Sort: CALLS desc (None last), then name asc ─────────────────────
    rows.sort_by(|a, b| match (a.calls, b.calls) {
        (Some(x), Some(y)) => y.cmp(&x).then_with(|| a.name.cmp(&b.name)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.name.cmp(&b.name),
    });

    // ── Filter ──────────────────────────────────────────────────────────
    let matched: Vec<&Row> = rows
        .iter()
        .filter(|r| filter_matches(&view.filter, r))
        .collect();
    let matched_n = matched.len();

    // ── Paging ──────────────────────────────────────────────────────────
    let (page_rows, footer) = paginate(&matched, view, matched_n);

    // ── Header ──────────────────────────────────────────────────────────
    let mut out = header_line(profile.name(), total, live, dormant, off);
    if view.filter != ToolsFilter::None {
        out.push_str(&format!(
            "\nfilter {word}: {matched_n} of {total}",
            word = filter_word(&view.filter),
        ));
    }
    out.push_str("\n\n");

    // ── Table ───────────────────────────────────────────────────────────
    out.push_str("| TOOL | SOURCE | MODE | STATE | CALLS | FAIL | LAST USED |\n");
    out.push_str("|---|---|---|---|---|---|---|\n");
    for row in &page_rows {
        out.push_str(&format!(
            "| {name} | {source} | {mode} | {state} | {calls} | {fail} | {last} |\n",
            name = row.name,
            source = row.source,
            mode = row.mode_word(),
            state = row.state_word(),
            calls = row
                .calls
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".into()),
            fail = "-",
            last = row.last_used,
        ));
    }

    if let Some(footer) = footer {
        out.push('\n');
        out.push_str(&footer);
        out.push('\n');
    }
    // The FAIL column is honest: per-tool failure counts need a phi-telemetry
    // field we do not have. Say so once, never fake a number.
    out.push_str(
        "\nFAIL is `-`: per-tool failure counts need a phi-telemetry field (not yet recorded); CALLS is the real count.\n",
    );
    out
}

/// Build one row from the collected facts. `is_disabled` wins over exposure.
#[allow(clippy::too_many_arguments)]
fn build_row(
    name: String,
    is_disabled: bool,
    exposure: &HashMap<String, ToolExposure>,
    profile: &crate::agent::faces::FaceProfile,
    activation: &phi_agent::ToolActivation,
    seen: &HashMap<String, usize>,
    now: usize,
    breakdown: &Option<HashMap<String, u32>>,
    failed_tools: &HashSet<String>,
) -> Row {
    let source = Source::of(&name).label();
    let mode = match profile.bucket(&name) {
        Some(crate::agent::faces::Bucket::Resident) | None => "resident",
        Some(crate::agent::faces::Bucket::Deferred) => "on demand",
        Some(crate::agent::faces::Bucket::Triggered) => "triggered",
    };

    let state = if is_disabled {
        "off"
    } else {
        match exposure.get(&name) {
            Some(ToolExposure::Direct) => "live",
            Some(ToolExposure::Deferred) => {
                if activation.is_active(&name) {
                    "live"
                } else {
                    "dormant"
                }
            }
            // Hidden tools are in the registry but never on the wire.
            Some(ToolExposure::Hidden) | None => "dormant",
        }
    };

    let calls = breakdown
        .as_ref()
        .map(|b| b.get(&name).copied().unwrap_or(0));
    let failed = failed_tools.contains(&name_key(&name));

    let last_used = match seen.get(&name) {
        Some(&at) if at >= now => "this turn".to_string(),
        Some(&at) => format!("{} turns ago", now - at),
        None => "never".to_string(),
    };

    Row {
        name,
        source,
        mode,
        state,
        calls,
        failed,
        last_used,
    }
}

/// The set of tools that appear in any turn where `tool_failed > 0`. Only
/// ever used to *select* rows for `/tools failing` — never rendered as a
/// count (that would exceed the data's precision).
fn failed_tool_set(metrics: Option<&phi_telemetry::SessionMetrics>) -> HashSet<String> {
    let mut set = HashSet::new();
    if let Some(m) = metrics {
        for turn in &m.turns {
            if turn.tool_failed > 0 {
                for name in &turn.tools_used {
                    set.insert(name_key(name));
                }
            }
        }
    }
    set
}

fn name_key(name: &str) -> String {
    name.to_string()
}

fn filter_matches(filter: &ToolsFilter, row: &Row) -> bool {
    match filter {
        ToolsFilter::None => true,
        ToolsFilter::Live => row.state == "live",
        ToolsFilter::Dormant => row.state == "dormant",
        ToolsFilter::Off => row.state == "off",
        ToolsFilter::Resident => row.mode == "resident",
        ToolsFilter::OnDemand => row.mode == "on demand",
        ToolsFilter::Triggered => row.mode == "triggered",
        ToolsFilter::Never => row.calls == Some(0),
        ToolsFilter::Failing => row.failed,
        ToolsFilter::Unknown => row.source == UNKNOWN_LABEL,
        ToolsFilter::Prefix(p) => {
            row.name.starts_with(p.as_str()) || row.source.starts_with(p.as_str())
        }
    }
}

const UNKNOWN_LABEL: &str = "⚠ unknown";

fn filter_word(filter: &ToolsFilter) -> String {
    match filter {
        ToolsFilter::None => "all".into(),
        ToolsFilter::Live => "live".into(),
        ToolsFilter::Dormant => "dormant".into(),
        ToolsFilter::Off => "off".into(),
        ToolsFilter::Resident => "resident".into(),
        ToolsFilter::OnDemand => "on-demand".into(),
        ToolsFilter::Triggered => "triggered".into(),
        ToolsFilter::Never => "never".into(),
        ToolsFilter::Failing => "failing".into(),
        ToolsFilter::Unknown => "unknown".into(),
        ToolsFilter::Prefix(p) => format!("source {p}"),
    }
}

/// Header: `tool face · {face} · {total} tools · {live} live[ · {dormant}
/// dormant][ · {off} off]`. Total is always present; the other segments show
/// only when non-zero (the common face has zero dormant/off nothing to say).
fn header_line(face: &str, total: usize, live: usize, dormant: usize, off: usize) -> String {
    let mut out = format!("tool face · {face} · {total} tools");
    if live > 0 {
        out.push_str(&format!(" · {live} live"));
    }
    if dormant > 0 {
        out.push_str(&format!(" · {dormant} dormant"));
    }
    if off > 0 {
        out.push_str(&format!(" · {off} off"));
    }
    out
}

/// Slice the matched rows to the requested page and return the page rows plus
/// an optional footer. `matched_n` is the filtered全 set size.
fn paginate<'a>(
    matched: &[&'a Row],
    view: &ToolsView,
    matched_n: usize,
) -> (Vec<&'a Row>, Option<String>) {
    if view.all {
        // Print everything. The `all N tools` footer only appears past the
        // threshold (≤ PAGE_SIZE says nothing about paging at all).
        let footer = (matched_n > PAGE_SIZE).then(|| format!("all {matched_n} tools"));
        let rows = matched.to_vec();
        return (rows, footer);
    }
    if matched_n <= PAGE_SIZE {
        // At or below the threshold: one page, no footer, no page words.
        return (matched.to_vec(), None);
    }
    let pages = matched_n.div_ceil(PAGE_SIZE);
    let page = view.page.clamp(1, pages);
    let start = (page - 1) * PAGE_SIZE;
    let end = (start + PAGE_SIZE).min(matched_n);
    let rows = matched[start..end].to_vec();
    let footer = if page < pages {
        format!(
            "page {page}/{pages} · {PAGE_SIZE} per page · /tools {} for next · /tools all shows all {matched_n}",
            page + 1
        )
    } else {
        format!("page {page}/{pages} · {PAGE_SIZE} per page · /tools 1 for first")
    };
    (rows, Some(footer))
}

/// Parse the argument tail of `/tools …` into a view (the grammar lives in
/// [`crate::external::commands`] which calls this). Pure.
pub(crate) fn filter_from_token(token: &str) -> Option<ToolsFilter> {
    let filter = match token {
        "live" => ToolsFilter::Live,
        "dormant" => ToolsFilter::Dormant,
        "off" => ToolsFilter::Off,
        "resident" => ToolsFilter::Resident,
        "on-demand" => ToolsFilter::OnDemand,
        "triggered" => ToolsFilter::Triggered,
        "never" => ToolsFilter::Never,
        "failing" => ToolsFilter::Failing,
        "unknown" => ToolsFilter::Unknown,
        // `/tools all` is not a filter — the caller flags `view.all`; we keep
        // the token recognized so the caller does not treat it as a prefix.
        "all" => ToolsFilter::None,
        "" => ToolsFilter::None,
        other => ToolsFilter::Prefix(other.to_string()),
    };
    Some(filter)
}
