//! Panel tests for [`super::tools_panel`]: the three axes, the observability
//! columns, filtering, paging, and the honesty/English constraints from the
//! design (`docs/superpowers/specs/2026-12-13-tool-observability-design.md`).
//!
//! Self-contained `Host` so these do not depend on the fakes in `tests.rs`.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use phi_agent::{McpServerConfig, Tool, ToolExposure, ToolRegistry};
use tokio::sync::RwLock;

use super::tools_panel::{self, ToolsFilter, ToolsView};
use super::{ExternalState, Source, ToolHost};

/// A host carrying a registry plus optional face state / session dir.
struct Host {
    registry: Arc<RwLock<ToolRegistry>>,
    face: Arc<crate::agent::trigger::FaceState>,
    session_dir: Option<PathBuf>,
}

impl Host {
    fn new() -> Self {
        Self {
            registry: Arc::new(RwLock::new(ToolRegistry::default())),
            face: crate::agent::trigger::FaceState::detached(),
            session_dir: None,
        }
    }

    fn with_face(mut self, face: Arc<crate::agent::trigger::FaceState>) -> Self {
        self.face = face;
        self
    }

    fn with_session_dir(mut self, dir: PathBuf) -> Self {
        self.session_dir = Some(dir);
        self
    }

    async fn register(&self, tool: Arc<dyn Tool>) {
        self.registry.write().await.register_arc(tool);
    }
}

#[async_trait]
impl ToolHost for Host {
    fn registry(&self) -> Arc<RwLock<ToolRegistry>> {
        Arc::clone(&self.registry)
    }
    async fn attach_mcp(&self, _config: McpServerConfig) -> Result<(), String> {
        Ok(())
    }
    async fn detach_mcp(&self, _name: &str) {}
    fn face_state(&self) -> Arc<crate::agent::trigger::FaceState> {
        Arc::clone(&self.face)
    }
    fn session_dir(&self) -> Option<PathBuf> {
        self.session_dir.clone()
    }
}

/// A bare no-op tool with a chosen exposure.
struct Probe(&'static str, ToolExposure);

#[async_trait]
impl Tool for Probe {
    fn name(&self) -> &'static str {
        self.0
    }
    fn description(&self) -> &'static str {
        "probe"
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object", "properties": {}})
    }
    fn exposure(&self) -> ToolExposure {
        self.1.clone()
    }
    async fn call(
        &self,
        _args: &serde_json::Value,
        _ctx: &phi_agent::ToolContext,
    ) -> phi_agent::AgentResult<Vec<phi_agent::Content>> {
        Ok(vec![])
    }
}

fn state() -> ExternalState {
    let dir = tempfile::tempdir().unwrap();
    let (gate, _p, _r, _m) = crate::approval::build_live_approval("auto", None);
    // Leak the tempdir path into the state's base by loading from a stable
    // temp path (the panel only reads `disabled`, which starts empty).
    ExternalState::load(dir.path(), dir.path(), gate)
}

/// Store a tool name into a leaked `&'static str` (tests only).
fn leak(name: &str) -> &'static str {
    Box::leak(name.to_string().into_boxed_str())
}

async fn render(state: &ExternalState, host: &Host, view: ToolsView) -> String {
    tools_panel::render(state, host, &view).await
}

// ── Three axes ──────────────────────────────────────────────────────────

#[tokio::test]
async fn direct_is_live_deferred_unmounted_is_dormant() {
    let state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    // A Deferred tool that is not activated reads dormant.
    host.register(Arc::new(Probe("WebFetch", ToolExposure::Deferred)))
        .await;

    let panel = render(&state, &host, ToolsView::default()).await;
    assert!(
        panel.contains("| Read | builtin | resident | live |"),
        "{panel}"
    );
    assert!(
        panel.contains("| WebFetch | builtin | on demand | dormant |"),
        "{panel}"
    );
}

#[tokio::test]
async fn activation_flips_dormant_to_live_live() {
    // Build a face whose activation ledger we control.
    let activation = phi_agent::ToolActivation::new();
    let face = Arc::new(crate::agent::trigger::FaceState::new(
        activation.clone(),
        None,
        crate::agent::faces::FaceProfile::face_default(),
    ));
    let state = state();
    let host = Host::new().with_face(Arc::clone(&face));
    host.register(Arc::new(Probe("WebFetch", ToolExposure::Deferred)))
        .await;

    let before = render(&state, &host, ToolsView::default()).await;
    assert!(before.contains("| WebFetch | builtin | on demand | dormant |"));

    // Opening it for the session flips the row to live — no restart needed.
    activation.activate("WebFetch");
    let after = render(&state, &host, ToolsView::default()).await;
    assert!(
        after.contains("| WebFetch | builtin | on demand | live |"),
        "{after}"
    );
}

#[tokio::test]
async fn disabled_tool_reads_off() {
    let mut state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    // Switch it off through the real path (removes from registry, records in
    // the disabled table).
    state.toggle_tool(&host, "Read", false).await;

    let panel = render(&state, &host, ToolsView::default()).await;
    assert!(
        panel.contains("| Read | builtin | resident | off |"),
        "{panel}"
    );
}

// ── Unknown source (the security anchor) ────────────────────────────────

#[tokio::test]
async fn unknown_bare_name_is_not_builtin() {
    let state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("deploy", ToolExposure::Direct)))
        .await;
    let panel = render(&state, &host, ToolsView::default()).await;
    assert!(panel.contains("| deploy | ⚠ unknown |"), "{panel}");
    assert!(!panel.contains("| deploy | builtin |"), "{panel}");
}

#[tokio::test]
async fn every_known_tool_is_builtin() {
    for name in crate::agent::faces::KNOWN_TOOLS {
        assert_eq!(
            Source::of(name),
            Source::Builtin,
            "KNOWN_TOOLS member {name} must classify as builtin"
        );
    }
    // A name outside it with no prefix is unknown.
    assert_eq!(Source::of("not_a_tool"), Source::Unknown);
}

// ── Sorting, observability columns ──────────────────────────────────────

#[tokio::test]
async fn calls_sort_descending_then_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut metrics = phi_telemetry::SessionMetrics::new("s".into(), "n".into(), "m".into());
    metrics.tool_breakdown.insert("Read".into(), 4);
    metrics.tool_breakdown.insert("Shell".into(), 1);
    phi_telemetry::save_metrics(&metrics, dir.path()).unwrap();
    let state = state();
    let host = Host::new().with_session_dir(dir.path().to_path_buf());
    host.register(Arc::new(Probe("Edit", ToolExposure::Direct)))
        .await;
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    host.register(Arc::new(Probe("Shell", ToolExposure::Direct)))
        .await;

    let panel = render(&state, &host, ToolsView::default()).await;
    let read = panel.find("| Read |").unwrap();
    let exec = panel.find("| Shell |").unwrap();
    let write = panel.find("| Edit |").unwrap();
    // Read (4) before Shell (1) before Edit (0).
    assert!(
        read < exec,
        "Read (4 calls) must sort before Shell\n{panel}"
    );
    assert!(exec < write, "Shell (1) must sort before Edit (0)\n{panel}");
}

#[tokio::test]
async fn fail_column_is_dash_and_footer_explains() {
    let state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    let panel = render(&state, &host, ToolsView::default()).await;
    // The row's FAIL cell is `-` (never a fabricated number).
    assert!(
        panel.contains("| Read | builtin | resident | live | - | - |"),
        "{panel}"
    );
    assert!(panel.contains("FAIL is `-`"), "{panel}");
}

#[tokio::test]
async fn last_used_tracks_turn_clock() {
    let activation = phi_agent::ToolActivation::new();
    let face = Arc::new(crate::agent::trigger::FaceState::new(
        activation,
        None,
        crate::agent::faces::FaceProfile::face_default(),
    ));
    face.bump_turn();
    face.bump_turn();
    face.bump_turn(); // turn 3
    face.note_use("Read"); // seen at turn 3 → "this turn"
    let state = state();
    let host = Host::new().with_face(Arc::clone(&face));
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    host.register(Arc::new(Probe("Edit", ToolExposure::Direct)))
        .await;

    let panel = render(&state, &host, ToolsView::default()).await;
    assert!(
        panel.contains("| Read | builtin | resident | live | - | - | this turn |"),
        "{panel}"
    );
    // Never recorded → "never".
    assert!(
        panel.contains("| Edit | builtin | resident | live | - | - | never |"),
        "{panel}"
    );
}

// ── Header counts + English-only ────────────────────────────────────────

#[tokio::test]
async fn header_carries_total_and_live() {
    let state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    host.register(Arc::new(Probe("WebFetch", ToolExposure::Deferred)))
        .await;
    let panel = render(&state, &host, ToolsView::default()).await;
    assert!(
        panel.starts_with("tool face · face-default · 2 tools · 1 live · 1 dormant"),
        "{panel}"
    );
}

#[tokio::test]
async fn all_visible_strings_are_ascii() {
    // The panel is English-only (product convention, no i18n). Assert no CJK.
    let state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    host.register(Arc::new(Probe("deploy", ToolExposure::Direct)))
        .await;
    let panel = render(&state, &host, ToolsView::default()).await;
    for ch in panel.chars() {
        assert!(
            (ch as u32) < 0x2E80,
            "non-English glyph {ch:?} (U+{:04X}) in panel",
            ch as u32
        );
    }
}

// ── Pagination ──────────────────────────────────────────────────────────

async fn host_with_n(n: usize) -> (Host, Vec<&'static str>) {
    let host = Host::new();
    let mut names = Vec::new();
    for i in 0..n {
        let name = leak(&format!("tool_{i:03}"));
        names.push(name);
        host.register(Arc::new(Probe(name, ToolExposure::Direct)))
            .await;
    }
    (host, names)
}

#[tokio::test]
async fn sixty_tools_has_no_footer() {
    let state = state();
    let (host, _) = host_with_n(60).await;
    let panel = render(&state, &host, ToolsView::default()).await;
    assert!(!panel.contains("page"), "{panel}");
    assert!(!panel.contains("for next"), "{panel}");
    assert!(!panel.contains("/tools 2"), "{panel}");
}

#[tokio::test]
async fn sixty_one_tools_pages_with_footer() {
    let state = state();
    let (host, _) = host_with_n(61).await;
    let panel = render(&state, &host, ToolsView::default()).await;
    assert!(panel.contains("page 1/2"), "{panel}");
    assert!(
        panel.contains("61 per page") || panel.contains("60 per page"),
        "{panel}"
    );
    assert!(panel.contains("/tools 2 for next"), "{panel}");
    assert!(panel.contains("/tools all shows all 61"), "{panel}");
}

#[tokio::test]
async fn all_mode_prints_everything() {
    let state = state();
    let (host, _) = host_with_n(61).await;
    let view = ToolsView {
        all: true,
        ..ToolsView::default()
    };
    let panel = render(&state, &host, view).await;
    assert!(panel.contains("all 61 tools"), "{panel}");
    // Both pages' rows are present (last tool of page 2).
    assert!(panel.contains("| tool_060 |"), "{panel}");
}

// ── Filtering ───────────────────────────────────────────────────────────

#[tokio::test]
async fn filter_live_and_dormant() {
    let state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    host.register(Arc::new(Probe("WebFetch", ToolExposure::Deferred)))
        .await;
    let live = render(
        &state,
        &host,
        ToolsView {
            filter: ToolsFilter::Live,
            ..ToolsView::default()
        },
    )
    .await;
    assert!(live.contains("filter live: 1 of 2"), "{live}");
    assert!(live.contains("| Read |"), "{live}");
    assert!(!live.contains("| WebFetch |"), "{live}");
}

#[tokio::test]
async fn filter_unknown_matches_unprefixed_nonbuiltin() {
    let state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("deploy", ToolExposure::Direct)))
        .await;
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    let panel = render(
        &state,
        &host,
        ToolsView {
            filter: ToolsFilter::Unknown,
            ..ToolsView::default()
        },
    )
    .await;
    assert!(panel.contains("filter unknown: 1 of 2"), "{panel}");
    assert!(panel.contains("| deploy | ⚠ unknown |"), "{panel}");
    assert!(!panel.contains("| Read |"), "{panel}");
}

#[tokio::test]
async fn filter_prefix_matches_source() {
    let state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("mcp.notion.search", ToolExposure::Direct)))
        .await;
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    let panel = render(
        &state,
        &host,
        ToolsView {
            filter: ToolsFilter::Prefix("mcp.notion".into()),
            ..ToolsView::default()
        },
    )
    .await;
    assert!(panel.contains("mcp.notion.search"), "{panel}");
    assert!(!panel.contains("| Read |"), "{panel}");
}

#[tokio::test]
async fn output_parses_as_eight_column_table() {
    let state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("Read", ToolExposure::Direct)))
        .await;
    let panel = render(&state, &host, ToolsView::default()).await;
    // Locate the header + separator, count the columns.
    let line = panel
        .lines()
        .find(|l| l.starts_with("| TOOL |"))
        .expect("table header");
    let cols = line.matches('|').count() - 1;
    assert_eq!(cols, 8, "the table must have 8 columns: {line}");
}

#[tokio::test]
async fn renders_as_a_box_at_eighty_columns() {
    // End-to-end: the panel's real markdown, drawn through phi-tui's table
    // renderer at 80 columns, must fit the budget and keep its borders — the
    // design's whole reason for going markdown. A representative row set
    // (longest tool names + widest source label) is what stresses the frame.
    let state = state();
    let host = Host::new();
    for name in ["Shell", "ViewImage", "script.deploy", "deploy"] {
        host.register(Arc::new(Probe(leak(name), ToolExposure::Direct)))
            .await;
    }
    let md = render(&state, &host, ToolsView::default()).await;
    let lines = phi_tui::markdown::render_markdown_with_width(&md, Some(80));
    let text: Vec<String> = lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect();
    // Every *box* row fits the pane. (Prose paragraphs around the table wrap
    // downstream in the transcript's `wrap_line_rows`; the table frame cannot
    // — that is exactly why it must fit here.)
    let is_box = |row: &str| {
        row.starts_with('┌') || row.starts_with('├') || row.starts_with('└') || row.starts_with('│')
    };
    for row in text.iter().filter(|r| is_box(r)) {
        let w: usize = unicode_width::UnicodeWidthStr::width(row.as_str());
        assert!(w <= 80, "box row overflows 80 cols ({w}): {row:?}");
    }
    // The box drew: a top border, a separator, a bottom border, and body rows.
    assert!(
        text.iter().any(|l| l.starts_with('┌')),
        "no top border: {text:?}"
    );
    assert!(
        text.iter().any(|l| l.starts_with('├')),
        "no separator: {text:?}"
    );
    assert!(
        text.iter().any(|l| l.starts_with('└')),
        "no bottom border: {text:?}"
    );
    let body: Vec<&String> = text.iter().filter(|l| l.starts_with('│')).collect();
    assert!(body.len() >= 4, "body rows must be drawn: {text:?}");
    for row in &body {
        assert!(
            row.ends_with('│'),
            "body row lost its right border: {row:?}"
        );
    }
    if std::env::var_os("PHIMINT_PROBE_BOX").is_some() {
        for row in &text {
            eprintln!("{row}");
        }
    }
}

/// Value: protects=the operator's reading of what a tool IS — a dispatch
/// alias is not an independent tool (the LLM never sees it; it only catches
/// hallucinated calls to another agent's name), so it must fold into its
/// target's row behind an ALIAS column and stop counting as a tool;
/// fails_when=aliases get their own rows or inflate the tool count.
/// why_new=the alias family read as three scary extra tools in session
/// 20261228_6918fe0c. seam=row collection; no_claim=about the dispatch.
#[tokio::test]
async fn aliases_fold_into_their_target_row() {
    let state = state();
    let host = Host::new();
    for name in ["Shell", "Edit"] {
        host.register(Arc::new(Probe(name, ToolExposure::Direct)))
            .await;
    }
    for name in ["Bash", "Workdir", "Write"] {
        host.register(Arc::new(Probe(name, ToolExposure::Hidden)))
            .await;
    }

    let panel = render(&state, &host, ToolsView::default()).await;
    assert!(
        panel.starts_with("tool face · face-default · 2 tools"),
        "aliases are not tools and must not inflate the count: {panel}"
    );
    for alias in ["Bash", "Workdir", "Write"] {
        assert!(
            !panel
                .lines()
                .any(|l| l.starts_with(&format!("| {alias} |"))),
            "`{alias}` must not get its own row: {panel}"
        );
    }
    let shell = panel
        .lines()
        .find(|l| l.starts_with("| Shell |"))
        .expect("Shell row");
    assert!(shell.ends_with("| Bash, Workdir |"), "{shell}");
    let edit = panel
        .lines()
        .find(|l| l.starts_with("| Edit |"))
        .expect("Edit row");
    assert!(edit.ends_with("| Write |"), "{edit}");
}

/// Value: protects=the hallucination signal the aliases exist to measure —
/// a caught stray call must surface on its target's row (count rolled up
/// into CALLS, the catch counted in the ALIAS cell) instead of vanishing
/// with its row; fails_when=alias calls disappear from the panel.
/// why_new=fold must not lose usage facts. seam=metrics -> row.
#[tokio::test]
async fn caught_alias_calls_surface_on_the_target_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut metrics = phi_telemetry::SessionMetrics::new("s".into(), "n".into(), "m".into());
    metrics.tool_breakdown.insert("Shell".into(), 1);
    metrics.tool_breakdown.insert("Bash".into(), 2);
    phi_telemetry::save_metrics(&metrics, dir.path()).unwrap();
    let state = state();
    let host = Host::new().with_session_dir(dir.path().to_path_buf());
    host.register(Arc::new(Probe("Shell", ToolExposure::Direct)))
        .await;
    host.register(Arc::new(Probe("Bash", ToolExposure::Hidden)))
        .await;

    let panel = render(&state, &host, ToolsView::default()).await;
    let shell = panel
        .lines()
        .find(|l| l.starts_with("| Shell |"))
        .expect("Shell row");
    assert!(
        shell.contains("| 3 |"),
        "family calls roll up (1 own + 2 caught): {shell}"
    );
    assert!(shell.ends_with("| Bash ×2 |"), "{shell}");
}

/// Value: protects=the anti-forgery anchor — a name the binary does not know
/// must keep reading `⚠ unknown` whatever its exposure, or the friendly
/// alias label becomes a costume any registration can wear; fails_when=
/// unknown names get the alias label or a "builtin" fallback.
/// why_new=the alias label must not weaken `Source::of`'s trust model.
#[tokio::test]
async fn an_unrecognized_name_stays_unknown_however_it_registers() {
    let state = state();
    let host = Host::new();
    host.register(Arc::new(Probe("deploy", ToolExposure::Hidden)))
        .await;
    host.register(Arc::new(Probe("publish", ToolExposure::Direct)))
        .await;

    let panel = render(&state, &host, ToolsView::default()).await;
    assert!(
        panel.contains("| deploy | ⚠ unknown | hidden | dormant |"),
        "{panel}"
    );
    assert!(
        panel.contains("| publish | ⚠ unknown | resident | live |"),
        "an external Direct tool still reads resident: {panel}"
    );
}
