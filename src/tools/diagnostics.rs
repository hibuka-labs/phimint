//! The diagnostics tool: pulls the LSP diagnostic cache (multi-server). A thin
//! `phi_agent::Tool` shell -- the core (file collection, summary formatting, LSP client and routing) lives in `code-intel`.
//!
//! The fast inner loop of the coding cycle: it reads each language server's
//! diagnostics and reports errors as you write (design S8.4),
//! emitting `file:line:col  code  message` summaries so the agent never has to
//! read raw compiler output. Files route to their language's server
//! (rust-analyzer, clangd, typescript-language-server, pylsp, jdtls, gopls,
//! ruby-lsp, intelephense); no server means fall back to a shell build
//! command (`cargo check` and friends).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use code_intel::diagnostics::{collect_code_files, format_diagnostics};
use code_intel::lang;
use code_intel::lsp::{LspClient, LspManager};
use phi_agent::{AgentResult, Content, Tool, ToolContext, ToolMetadata};
use serde_json::{Value, json};

/// Upper bound on waiting for an LSP server handshake (cold start is ~1-2 s; this is the fallback).
const STARTUP_TIMEOUT_MS: u64 = 15_000;
/// How long to wait for the servers to answer a changed sync before the
/// report admits it may lag. Replaces the blind settle: the fast path —
/// every changed doc answered — returns immediately, and the slow path
/// waits this long before labeling instead of lying (the false-clean bug).
const CONVERGE_BUDGET_MS: u64 = 4_000;
/// Converge poll interval.
const CONVERGE_POLL_MS: u64 = 250;

/// The tool that pulls current LSP diagnostics (pull-style, multi-server).
pub struct DiagnosticsTool {
    manager: Arc<LspManager>,
    workspace_root: PathBuf,
}

impl DiagnosticsTool {
    pub fn new(manager: Arc<LspManager>, workspace_root: PathBuf) -> Self {
        Self {
            manager,
            workspace_root,
        }
    }
}

#[async_trait]
impl Tool for DiagnosticsTool {
    fn name(&self) -> &'static str {
        "diagnostics"
    }

    fn description(&self) -> &'static str {
        "Pull the current LSP diagnostics (errors/warnings) for the workspace as `file:line:col  code  message` lines, without recompiling. Files are routed to their language's server (rust-analyzer, clangd, typescript-language-server, pylsp, jdtls, gopls, ruby-lsp, intelephense). Use after editing code for a fast error check; `execute_command` with a full build (`cargo check` or the project's build command) remains the authoritative check."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Optional workspace-relative file or directory to restrict diagnostics to. Defaults to the whole workspace."
                }
            },
            "required": []
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata {
            name: self.name().to_string(),
            description: "Pull LSP diagnostics for the workspace.".to_string(),
            origin: "phimint".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            requirements: vec![],
        }
    }

    async fn call(&self, args: &Value, _ctx: &ToolContext) -> AgentResult<Vec<Content>> {
        let path = args
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        // 1) Collect source files, route them by language to their server and sync (blocking I/O -> spawn_blocking).
        let manager = self.manager.clone();
        let root = self.workspace_root.clone();
        let files_result = {
            let root = root.clone();
            tokio::task::spawn_blocking(move || {
                let (files, scope) = collect_code_files(&root, path.as_deref())?;
                // The servers in use (deduped by Arc pointer, for the later health/snapshot).
                let mut clients: Vec<Arc<LspClient>> = Vec::new();
                let mut synced = 0usize;
                for f in &files {
                    let Some(client) = manager.client_for(f) else {
                        continue; // no LSP server for this language — fall back to a shell build.
                    };
                    let Some(language_id) = lang::lsp_language_id(&f.to_string_lossy()) else {
                        continue;
                    };
                    if let Ok(content) = std::fs::read_to_string(f) {
                        if !clients.iter().any(|c| Arc::ptr_eq(c, &client)) {
                            clients.push(client.clone());
                        }
                        client.sync(f, &content, language_id);
                        synced += 1;
                    }
                }
                Ok::<_, String>((files, synced, scope, clients))
            })
            .await
        };
        let (files, synced, scope, clients) = match files_result {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => return Ok(vec![Content::text(format!("[Error]: {e}"))]),
            Err(e) => {
                return Ok(vec![Content::text(format!(
                    "[Error]: diagnostics task failed: {e}"
                ))]);
            }
        };
        if files.is_empty() {
            return Ok(vec![Content::text(
                "No source files found to diagnose in the workspace.".to_string(),
            )]);
        }
        if clients.is_empty() {
            return Ok(vec![Content::text(
                "No LSP server is registered for these files' languages - run a build command (e.g. `cargo check`) via `execute_command` instead."
                    .to_string(),
            )]);
        }

        tracing::info!(files = synced, "diagnostics: synced files to LSP servers");

        // 2) Wait for every handshake; any failure is reported explicitly rather than claiming "no diagnostics".
        wait_ready(&clients).await;
        if let Some(e) = first_health_error(&clients) {
            return Ok(vec![Content::text(format!(
                "[Error]: diagnostics unavailable - {e}. Run a build command (e.g. `cargo check`) instead."
            ))]);
        }

        // 3) Converge: a clean cache is only honest once the servers have
        // answered the changed docs (the false-clean guard). Bounded wait —
        // the fast path returns as soon as the answers land — and whatever
        // is still pending goes into the report as a lag note.
        let unpublished = wait_converged_by(
            {
                let clients = clients.clone();
                move || {
                    clients
                        .iter()
                        .flat_map(|c| c.awaiting_publish())
                        .collect::<std::collections::BTreeSet<_>>()
                        .into_iter()
                        .collect()
                }
            },
            Duration::from_millis(CONVERGE_BUDGET_MS),
            Duration::from_millis(CONVERGE_POLL_MS),
        )
        .await;

        // 4) Merge the per-server snapshots, filter by range, format.
        let snapshot: Vec<_> = clients.iter().flat_map(|c| c.snapshot()).collect();
        let filtered: Vec<_> = match &scope {
            Some(sp) => snapshot
                .into_iter()
                .filter(|(p, _)| p.starts_with(sp))
                .collect(),
            None => snapshot,
        };
        let summary = format_diagnostics(&filtered, &root);
        Ok(vec![Content::text(with_stale_note(
            summary,
            &unpublished,
            &root,
        ))])
    }
}

/// Wait for every server handshake (returns early on any startup failure or timeout rather than waiting pointlessly).
async fn wait_ready(clients: &[Arc<LspClient>]) {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(STARTUP_TIMEOUT_MS);
    loop {
        if clients.iter().all(|c| c.health().is_ok()) {
            return;
        }
        if clients.iter().any(|c| c.failed_error().is_some()) {
            return; // a server failed to start; the error is already recorded.
        }
        if tokio::time::Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The first health error, or `None` when every server is ready.
fn first_health_error(clients: &[Arc<LspClient>]) -> Option<String> {
    clients.iter().find_map(|c| c.health().err())
}

/// Poll the staleness probe until every changed doc has been answered or
/// the budget expires; returns whatever is still pending. The probe is
/// injected (the real one unions every client's `awaiting_publish`) so the
/// timing contract is testable without a live server.
async fn wait_converged_by<F: Fn() -> Vec<PathBuf>>(
    probe: F,
    budget: Duration,
    tick: Duration,
) -> Vec<PathBuf> {
    let deadline = tokio::time::Instant::now() + budget;
    loop {
        let pending = probe();
        if pending.is_empty() {
            return Vec::new(); // the fast path — the answers landed.
        }
        if tokio::time::Instant::now() >= deadline {
            return pending; // the report must admit the lag.
        }
        tokio::time::sleep(tick).await;
    }
}

/// The honesty note for still-unanswered docs: names up to five (relative
/// to the root), counts the rest. `None` when nothing is pending — a
/// report the servers vouch for needs no disclaimer.
fn stale_note(unpublished: &[PathBuf], root: &Path) -> Option<String> {
    if unpublished.is_empty() {
        return None;
    }
    let names: Vec<String> = unpublished
        .iter()
        .take(5)
        .map(|p| p.strip_prefix(root).unwrap_or(p).display().to_string())
        .collect();
    let mut files = names.join(", ");
    if unpublished.len() > 5 {
        files.push_str(&format!(", +{} more", unpublished.len() - 5));
    }
    Some(format!(
        "note: {} file(s) have not been re-published since their edits ({files}) — \
         the results above may lag; re-run `diagnostics` or run the build for authority.",
        unpublished.len()
    ))
}

/// Append the honesty note to the summary (pure assembly — the tested part).
fn with_stale_note(mut summary: String, unpublished: &[PathBuf], root: &Path) -> String {
    if let Some(note) = stale_note(unpublished, root) {
        summary.push('\n');
        summary.push_str(&note);
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> ToolContext {
        ToolContext::for_test()
    }

    fn text(out: &[Content]) -> String {
        out.iter()
            .filter_map(|c| match c {
                Content::Text { text } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// A manager with an empty routing table (no servers): `client_for` is always
    /// `None`, and lazy startup guarantees no real LSP process is ever spawned.
    fn manager(root: &std::path::Path) -> Arc<LspManager> {
        Arc::new(LspManager::new(
            root.to_path_buf(),
            code_intel::lsp::ClientInfo {
                name: "phimint-test".into(),
                version: None,
            },
            |_path| None,
        ))
    }

    #[test]
    fn metadata_carries_identity() {
        let tool = DiagnosticsTool::new(
            manager(std::env::temp_dir().as_path()),
            std::env::temp_dir(),
        );
        assert_eq!(tool.name(), "diagnostics");
        let md = tool.metadata();
        assert_eq!(md.name, "diagnostics");
        assert_eq!(md.origin, "phimint");
        assert!(tool.schema()["properties"].get("path").is_some());
    }

    #[tokio::test]
    async fn empty_workspace_reports_no_files() {
        let dir = tempfile::tempdir().unwrap();
        let tool = DiagnosticsTool::new(manager(dir.path()), dir.path().to_path_buf());

        let out = tool.call(&json!({}), &ctx()).await.unwrap();
        assert!(
            text(&out).contains("No source files found"),
            "{}",
            text(&out)
        );
    }

    #[tokio::test]
    async fn no_server_degrades_to_build_hint() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("lib.rs"), "pub fn f() {}\n").unwrap();
        let tool = DiagnosticsTool::new(manager(dir.path()), dir.path().to_path_buf());

        let out = tool.call(&json!({}), &ctx()).await.unwrap();
        assert!(
            text(&out).contains("No LSP server is registered"),
            "{}",
            text(&out)
        );
        assert!(text(&out).contains("cargo check"), "{}", text(&out));
    }

    // ── The false-clean guard: converge wait + honesty note ─────────────

    /// protects: the fast path — once every changed doc has been answered
    /// the wait returns immediately (no blind settle on every call).
    /// fails_when: the tool always pays the full budget.
    #[tokio::test]
    async fn converge_returns_early_once_the_answers_land() {
        let polls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let probe_polls = polls.clone();
        let pending = wait_converged_by(
            move || {
                if probe_polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2 {
                    vec![PathBuf::from("/w/a.rs")]
                } else {
                    vec![]
                }
            },
            Duration::from_millis(500),
            Duration::from_millis(5),
        )
        .await;
        assert!(pending.is_empty(), "converged — early return");
        assert!(
            polls.load(std::sync::atomic::Ordering::SeqCst) <= 3,
            "returned long before the budget"
        );
    }

    /// protects: the slow path — docs still unanswered at the budget are
    /// reported, so the caller can admit the lag instead of claiming clean
    /// (the false-clean bug). fails_when: a cold cache is reported as "no
    /// problems" with no disclaimer.
    #[tokio::test]
    async fn converge_reports_the_still_pending_after_the_budget() {
        let late = wait_converged_by(
            || vec![PathBuf::from("/w/a.rs")],
            Duration::from_millis(30),
            Duration::from_millis(5),
        )
        .await;
        assert_eq!(
            late,
            vec![PathBuf::from("/w/a.rs")],
            "the unanswered doc must be reported"
        );
    }

    /// protects: the note is honest and locatable — names the files
    /// relative to the root, says what it means ("may lag"), and never
    /// appears for a report the servers vouch for. fails_when: absolute
    /// paths leak, or a converged report carries a scare note.
    #[test]
    fn the_stale_note_names_the_files_relative_to_the_root() {
        let note = stale_note(&[PathBuf::from("/w/src/a.rs")], Path::new("/w")).expect("note");
        assert!(note.contains("src/a.rs"), "{note}");
        assert!(note.contains("may lag"), "{note}");
        assert!(stale_note(&[], Path::new("/w")).is_none());
    }

    /// protects: the note only rides a report with unanswered docs — a
    /// report the servers vouch for comes back untouched. fails_when: every
    /// report grows a scare note, or a lagging one loses it.
    #[test]
    fn the_note_only_rides_a_report_with_unanswered_docs() {
        let root = Path::new("/w");
        assert_eq!(
            with_stale_note("clean".to_string(), &[], root),
            "clean",
            "a vouched report needs no disclaimer"
        );
        let ridden = with_stale_note("errs".to_string(), &[PathBuf::from("/w/a.rs")], root);
        assert!(ridden.starts_with("errs\n"), "{ridden}");
        assert!(ridden.contains("may lag"), "{ridden}");
    }

    /// protects: the list caps at five with the rest counted (the note is
    /// one line, not a wall). fails_when: the note floods the report.
    #[test]
    fn the_stale_note_caps_the_file_list() {
        let files: Vec<PathBuf> = (0..7)
            .map(|i| PathBuf::from(format!("/w/f{i}.rs")))
            .collect();
        let note = stale_note(&files, Path::new("/w")).expect("note");
        assert!(note.contains("f4.rs"), "{note}");
        assert!(!note.contains("f5.rs"), "the list caps at five: {note}");
        assert!(note.contains("+2 more"), "{note}");
        assert!(note.contains("7 file(s)"), "{note}");
    }
}
