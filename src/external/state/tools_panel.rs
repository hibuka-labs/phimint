//! The `/tools` observability panel: one read-only markdown table answering
//! what tools exist, where they come from, how their face declares them,
//! whether they are callable *right now*, and how much they have been used.
//!
//! Design: `docs/superpowers/specs/2026-12-13-tool-observability-design.md`.
//!
//! Three orthogonal axes plus the observability columns:
//! - **SOURCE** — [`super::Source`] (builtin / mcp.* / script.* / plugin.* /
//!   `alias → <target>` / `⚠ unknown`). `unknown` is the truthful anchor: a
//!   bare name that is not in the compile-time
//!   [`KNOWN_TOOLS`](crate::agent::faces::KNOWN_TOOLS) array or the
//!   `DISPATCH_ALIASES` table is not a builtin, whatever a config file
//!   claims.
//! - **MODE** — the face declaration
//!   ([`FaceProfile::bucket`](crate::agent::faces::FaceProfile::bucket)):
//!   `resident` / `on demand` / `triggered`. External tools are `Direct`, so
//!   they read `resident`; a `Hidden` registry entry (a dispatch alias) reads
//!   `hidden`.
//! - **STATE** — what the engine will put on the wire this turn: `off`
//!   (removed from the registry), `live` (`Direct`, or an activated
//!   `Deferred`), `dormant` (a `Deferred`/`Hidden` tool in the registry that
//!   is not on the wire). STATE must agree with `definitions_filtered` —
//!   "can the model call it", not "is it registered".
//! - **ALIAS** — dispatch aliases folded into the target's row. The model
//!   never sees an alias (`Hidden`, off the schema); it only catches
//!   hallucinated calls under another agent's name, and the catch count
//!   rides the cell (`Bash ×2`). An alias is not a tool: no row, no count
//!   in the header.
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
    /// The `ALIAS` cell: dispatch aliases folded into this row, each with
    /// its caught-call count, empty when the tool has none.
    alias: String,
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

    // ── Dispatch aliases fold into their target's row ────────────────────
    // A dispatch alias is not an independent tool: the model never sees it
    // (`Hidden`, off the schema) — it only catches hallucinated calls under
    // another agent's name. So it gets no row and no tool count; it rides
    // its target's ALIAS cell. An alias whose target is not present (a
    // third-party registration) keeps its own row.
    let alias_target: HashMap<&str, &str> = crate::external::state::DISPATCH_ALIASES
        .iter()
        .map(|(alias, target)| (*alias, *target))
        .collect();
    let present: std::collections::HashSet<String> = names.iter().cloned().collect();
    let mut folded: HashMap<String, Vec<String>> = HashMap::new();
    names.retain(|name| match alias_target.get(name.as_str()) {
        Some(&target) if present.contains(target) => {
            folded
                .entry(target.to_string())
                .or_default()
                .push(name.clone());
            false
        }
        _ => true,
    });
    for list in folded.values_mut() {
        list.sort();
    }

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
            &folded,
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
            &folded,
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
    out.push_str("| TOOL | SOURCE | MODE | STATE | CALLS | FAIL | LAST USED | ALIAS |\n");
    out.push_str("|---|---|---|---|---|---|---|---|\n");
    for row in &page_rows {
        out.push_str(&format!(
            "| {name} | {source} | {mode} | {state} | {calls} | {fail} | {last} | {alias} |\n",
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
            alias = row.alias,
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
    folded: &HashMap<String, Vec<String>>,
) -> Row {
    let source = Source::of(&name).label();
    let mode = match profile.bucket(&name) {
        Some(crate::agent::faces::Bucket::Resident) => "resident",
        Some(crate::agent::faces::Bucket::Deferred) => "on demand",
        Some(crate::agent::faces::Bucket::Triggered) => "triggered",
        // Not on the face. An external `Direct` tool rides every request, so
        // it reads `resident`; a `Hidden` registry entry (a dispatch alias) is
        // registered but never on the wire — say so, never claim residency.
        None => match exposure.get(&name) {
            Some(ToolExposure::Hidden) => "hidden",
            _ => "resident",
        },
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

    // A dispatch alias folds into its target's row: the ALIAS cell carries
    // the caught names (each with its catch count), CALLS rolls the family
    // up, and LAST USED is the family's most recent.
    let aliases = folded.get(&name);
    let alias_cell = aliases
        .map(|list| {
            list.iter()
                .map(
                    |a| match breakdown.as_ref().and_then(|b| b.get(a).copied()) {
                        Some(n) if n > 0 => format!("{a} ×{n}"),
                        _ => a.clone(),
                    },
                )
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();

    let calls = breakdown.as_ref().map(|b| {
        let own = b.get(&name).copied().unwrap_or(0);
        let caught = aliases.map_or(0, |list| {
            list.iter()
                .map(|a| b.get(a).copied().unwrap_or(0))
                .sum::<u32>()
        });
        own + caught
    });
    let failed = failed_tools.contains(&name_key(&name))
        || aliases.is_some_and(|list| list.iter().any(|a| failed_tools.contains(&name_key(a))));

    let last_used = {
        let mut best = seen.get(&name).copied();
        if let Some(list) = aliases {
            for a in list {
                if let Some(at) = seen.get(a).copied() {
                    best = Some(best.map_or(at, |b| b.max(at)));
                }
            }
        }
        match best {
            Some(at) if at >= now => "this turn".to_string(),
            Some(at) => format!("{} turns ago", now - at),
            None => "never".to_string(),
        }
    };

    Row {
        name,
        source,
        mode,
        state,
        calls,
        failed,
        last_used,
        alias: alias_cell,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, source: &str, mode: &'static str, state: &'static str) -> Row {
        Row {
            name: name.to_string(),
            source: source.to_string(),
            mode,
            state,
            calls: None,
            failed: false,
            last_used: "never".to_string(),
            alias: String::new(),
        }
    }

    fn rows(n: usize) -> Vec<Row> {
        (0..n)
            .map(|i| row(&format!("tool{i:02}"), "builtin", "resident", "live"))
            .collect()
    }

    // ── The token grammar ────────────────────────────────────────────────

    #[test]
    fn every_known_word_maps_to_its_filter() {
        let pairs = [
            ("live", ToolsFilter::Live),
            ("dormant", ToolsFilter::Dormant),
            ("off", ToolsFilter::Off),
            ("resident", ToolsFilter::Resident),
            ("on-demand", ToolsFilter::OnDemand),
            ("triggered", ToolsFilter::Triggered),
            ("never", ToolsFilter::Never),
            ("failing", ToolsFilter::Failing),
            ("unknown", ToolsFilter::Unknown),
        ];
        for (word, want) in pairs {
            assert_eq!(filter_from_token(word), Some(want.clone()), "{word}");
        }
    }

    #[test]
    fn all_is_recognized_as_no_filter() {
        assert_eq!(filter_from_token("all"), Some(ToolsFilter::None));
    }

    #[test]
    fn an_empty_tail_is_no_filter() {
        assert_eq!(filter_from_token(""), Some(ToolsFilter::None));
    }

    #[test]
    fn an_unknown_word_falls_back_to_a_prefix() {
        assert_eq!(
            filter_from_token("mcp.notion"),
            Some(ToolsFilter::Prefix("mcp.notion".to_string()))
        );
    }

    // ── The filter label ─────────────────────────────────────────────────

    #[test]
    fn every_filter_has_a_word() {
        let pairs = [
            (ToolsFilter::None, "all"),
            (ToolsFilter::Live, "live"),
            (ToolsFilter::Dormant, "dormant"),
            (ToolsFilter::Off, "off"),
            (ToolsFilter::Resident, "resident"),
            (ToolsFilter::OnDemand, "on-demand"),
            (ToolsFilter::Triggered, "triggered"),
            (ToolsFilter::Never, "never"),
            (ToolsFilter::Failing, "failing"),
            (ToolsFilter::Unknown, "unknown"),
        ];
        for (filter, want) in pairs {
            assert_eq!(filter_word(&filter), want);
        }
    }

    #[test]
    fn a_prefix_filter_names_its_source() {
        let filter = ToolsFilter::Prefix("mcp.notion".to_string());
        assert_eq!(filter_word(&filter), "source mcp.notion");
    }

    // ── The header ───────────────────────────────────────────────────────

    #[test]
    fn the_header_always_carries_the_total() {
        let line = header_line("default", 12, 0, 0, 0);
        assert!(line.contains("12 tools"), "{line}");
        assert!(!line.contains("live"), "{line}");
        assert!(!line.contains("dormant"), "{line}");
        assert!(!line.contains("off"), "{line}");
    }

    #[test]
    fn the_header_shows_only_the_non_zero_segments() {
        let line = header_line("default", 12, 7, 0, 5);
        assert!(line.contains("7 live"), "{line}");
        assert!(!line.contains("dormant"), "{line}");
        assert!(line.contains("5 off"), "{line}");
    }

    // ── Paging ───────────────────────────────────────────────────────────

    #[test]
    fn at_or_below_the_threshold_everything_prints_and_nothing_is_said_about_paging() {
        let all = rows(PAGE_SIZE);
        let refs: Vec<&Row> = all.iter().collect();
        let view = ToolsView::default();
        let (page_rows, footer) = paginate(&refs, &view, PAGE_SIZE);
        assert_eq!(page_rows.len(), PAGE_SIZE);
        assert!(footer.is_none(), "{footer:?}");
    }

    #[test]
    fn above_the_threshold_the_footer_names_the_next_page() {
        let all = rows(PAGE_SIZE + 1);
        let refs: Vec<&Row> = all.iter().collect();
        let view = ToolsView::default();
        let (page_rows, footer) = paginate(&refs, &view, PAGE_SIZE + 1);
        assert_eq!(page_rows.len(), PAGE_SIZE);
        let footer = footer.unwrap();
        assert!(footer.contains("page 1/2"), "{footer}");
        assert!(footer.contains("/tools 2 for next"), "{footer}");
    }

    #[test]
    fn a_page_past_the_end_clamps_to_the_last_page() {
        let all = rows(PAGE_SIZE + 1);
        let refs: Vec<&Row> = all.iter().collect();
        let view = ToolsView {
            filter: ToolsFilter::None,
            page: 99,
            all: false,
        };
        let (page_rows, footer) = paginate(&refs, &view, PAGE_SIZE + 1);
        assert_eq!(page_rows.len(), 1);
        let footer = footer.unwrap();
        assert!(footer.contains("page 2/2"), "{footer}");
        assert!(footer.contains("/tools 1 for first"), "{footer}");
    }

    #[test]
    fn the_all_mode_prints_everything_and_names_no_page() {
        let all = rows(PAGE_SIZE + 1);
        let refs: Vec<&Row> = all.iter().collect();
        let view = ToolsView {
            filter: ToolsFilter::None,
            page: 1,
            all: true,
        };
        let (page_rows, footer) = paginate(&refs, &view, PAGE_SIZE + 1);
        assert_eq!(page_rows.len(), PAGE_SIZE + 1);
        let footer = footer.unwrap();
        assert!(!footer.contains("per page"), "{footer}");
        assert!(footer.contains("all"), "{footer}");
    }

    // ── Row selection ────────────────────────────────────────────────────

    #[test]
    fn the_filters_select_by_state() {
        let live = row("a", "builtin", "resident", "live");
        let dormant = row("b", "builtin", "resident", "dormant");
        let off = row("c", "builtin", "resident", "off");
        assert!(filter_matches(&ToolsFilter::Live, &live));
        assert!(!filter_matches(&ToolsFilter::Live, &dormant));
        assert!(filter_matches(&ToolsFilter::Dormant, &dormant));
        assert!(filter_matches(&ToolsFilter::Off, &off));
    }

    #[test]
    fn the_filters_select_by_mode() {
        let resident = row("a", "builtin", "resident", "live");
        let on_demand = row("b", "builtin", "on demand", "live");
        let triggered = row("c", "builtin", "triggered", "live");
        assert!(filter_matches(&ToolsFilter::Resident, &resident));
        assert!(filter_matches(&ToolsFilter::OnDemand, &on_demand));
        assert!(filter_matches(&ToolsFilter::Triggered, &triggered));
        assert!(!filter_matches(&ToolsFilter::Resident, &on_demand));
    }

    #[test]
    fn the_never_filter_selects_a_tool_with_zero_calls() {
        let mut r = row("a", "builtin", "resident", "live");
        r.calls = Some(0);
        assert!(filter_matches(&ToolsFilter::Never, &r));
        r.calls = Some(3);
        assert!(!filter_matches(&ToolsFilter::Never, &r));
    }

    #[test]
    fn the_failing_filter_selects_the_failed_rows() {
        let mut r = row("a", "builtin", "resident", "live");
        assert!(!filter_matches(&ToolsFilter::Failing, &r));
        r.failed = true;
        assert!(filter_matches(&ToolsFilter::Failing, &r));
    }

    #[test]
    fn the_unknown_filter_selects_the_unknown_source() {
        let unknown = row("a", UNKNOWN_LABEL, "resident", "live");
        assert!(filter_matches(&ToolsFilter::Unknown, &unknown));
        let builtin = row("b", "builtin", "resident", "live");
        assert!(!filter_matches(&ToolsFilter::Unknown, &builtin));
    }

    #[test]
    fn a_prefix_filter_matches_the_name_or_the_source() {
        let r = row("mcp.notion.search", "mcp.notion.*", "resident", "live");
        assert!(filter_matches(
            &ToolsFilter::Prefix("mcp.notion".to_string()),
            &r
        ));
        let script = row("script.build", "script.build", "resident", "live");
        assert!(filter_matches(
            &ToolsFilter::Prefix("script.".to_string()),
            &script
        ));
        assert!(!filter_matches(
            &ToolsFilter::Prefix("mcp.".to_string()),
            &script
        ));
    }

    #[test]
    fn the_no_filter_selects_everything() {
        let r = row("a", "builtin", "resident", "live");
        assert!(filter_matches(&ToolsFilter::None, &r));
    }

    // ── The failed-tool set ──────────────────────────────────────────────

    #[test]
    fn the_failed_set_is_empty_without_metrics() {
        assert!(failed_tool_set(None).is_empty());
    }

    #[test]
    fn the_failed_set_collects_the_tools_of_a_failing_turn() {
        let mut metrics = phi_telemetry::SessionMetrics::new(
            "s1".to_string(),
            "n1".to_string(),
            "test-model".to_string(),
        );
        let mut turn = phi_telemetry::TurnMetrics::new(
            1,
            "2026-12-24T00:00:00Z".to_string(),
            10,
            "test-model".to_string(),
            "go".to_string(),
            phi_telemetry::TurnOutcome::ToolCalls,
        );
        turn.tools_used = vec!["Shell".to_string(), "Read".to_string()];
        turn.tool_failed = 1;
        metrics.turns.push(turn);
        // A green turn contributes nothing.
        let mut green = phi_telemetry::TurnMetrics::new(
            2,
            "2026-12-24T00:00:01Z".to_string(),
            10,
            "test-model".to_string(),
            "go".to_string(),
            phi_telemetry::TurnOutcome::ToolCalls,
        );
        green.tools_used = vec!["Write".to_string()];
        green.tool_failed = 0;
        metrics.turns.push(green);

        let failed = failed_tool_set(Some(&metrics));
        assert!(failed.contains("Shell"), "{failed:?}");
        assert!(failed.contains("Read"), "{failed:?}");
        assert!(!failed.contains("Write"), "{failed:?}");
    }
}
