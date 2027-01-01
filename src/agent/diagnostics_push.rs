//! The hidden code-check push ledger.
//!
//! Language-server findings routinely land *after* the edit tool returned
//! (analysis lags writes), so they can never be part of that tool result.
//! The LSP publish hook feeds every server answer here; only actionable
//! Error/Warning entries survive, and a coalesced findings line is delivered
//! automatically to the model through three legs:
//!
//! - **hint band** — the next tool call's result tail ([`take_line`] from
//!   `TriggerPolicy::after_call_hint`): in-band, persisted, model-visible.
//! - **turn end** — a text-only turn end with no tool call left to carry the
//!   hint gets the line as a `follow_up_message` ([`PushRescueMiddleware`]).
//! - **late delivery** — a publish that arrives after a turn ended is appended
//!   to the next request's tail as an ephemeral request-local message by the
//!   middleware's `on_pre_llm` fallback, one-shot. It never edits the system
//!   prompt: the system block heads the provider's cached prefix, so rewriting
//!   it would re-bill the whole conversation for one notice.
//!
//! Clean files, unsupported languages, and unavailable servers stay silent:
//! the model never learns a language server exists, and no fake green light
//! is ever reported. Delivery is content-addressed: an identical re-publish
//! wave is suppressed, an empty answer clears stale pending findings, and a
//! genuinely changed set always delivers.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use code_intel::lsp::{DiagnosticEntry, Severity};

/// One ledger key per document, whatever alias reports it. The server echoes
/// paths through `file://` URIs and some canonicalize on their side, so the
/// same file can arrive as `/tmp/x.py` (the Edit target) and `/private/tmp/x.py`
/// (the publish) — two keys mean one file queued twice and `clear_pending`
/// missing both. Canonicalize when the file exists; fall back to the raw path.
/// Shared with the probe so the sync path, the ledger key and the server's
/// URI all name the document the same way.
pub(crate) fn key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// At most this many diagnostic rows ride one notice (the header keeps the
/// true totals).
const MAX_LINES: usize = 8;
/// Hard character budget for one notice.
const MAX_CHARS: usize = 1200;
/// Per-message cap so one pathological server message cannot crowd out the
/// rest of the notice.
const MAX_MESSAGE_CHARS: usize = 160;

/// One pending file: the workspace root it was reported under (for relative
/// display) and the actionable entries from its latest server answer.
#[derive(Clone)]
struct PendingFile {
    workspace_root: PathBuf,
    entries: Vec<DiagnosticEntry>,
}

/// The ledger: pending findings per file and the last entry set each file
/// delivered (the echo-suppression key).
struct Ledger {
    pending: BTreeMap<PathBuf, PendingFile>,
    last_delivered: BTreeMap<PathBuf, Vec<DiagnosticEntry>>,
}

static LEDGER: Mutex<Ledger> = Mutex::new(Ledger {
    pending: BTreeMap::new(),
    last_delivered: BTreeMap::new(),
});

/// Keep only Error/Warning entries, sorted deterministically (errors first,
/// then position).
fn actionable(entries: &[DiagnosticEntry]) -> Vec<DiagnosticEntry> {
    let mut out: Vec<DiagnosticEntry> = entries
        .iter()
        .filter(|e| matches!(e.severity, Severity::Error | Severity::Warning))
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        let rank = |s: Severity| if s == Severity::Error { 0u8 } else { 1u8 };
        rank(a.severity)
            .cmp(&rank(b.severity))
            .then(a.line.cmp(&b.line))
            .then(a.column.cmp(&b.column))
            .then(a.message.cmp(&b.message))
    });
    out
}

/// Queue one server answer for `path`. Called from the LSP driver thread —
/// cheap, no allocation beyond the map entries.
///
/// An answer with no Error/Warning clears both the pending entry and the
/// delivered fingerprint for that file (the file is clean again). An answer
/// identical to what the model last received is an echo and is dropped.
pub fn publish(path: &Path, entries: &[DiagnosticEntry], workspace_root: &Path) {
    let path = key(path);
    let workspace_root = key(workspace_root);
    let active = actionable(entries);
    let mut ledger = LEDGER.lock().expect("push ledger poisoned");
    if active.is_empty() {
        ledger.pending.remove(&path);
        ledger.last_delivered.remove(&path);
        tracing::debug!(path = %path.display(), "code-check: clean answer — pending retracted");
        return;
    }
    if ledger.last_delivered.get(&path) == Some(&active) {
        ledger.pending.remove(&path);
        tracing::debug!(path = %path.display(), "code-check: identical echo suppressed");
        return;
    }
    let errors = active
        .iter()
        .filter(|e| e.severity == Severity::Error)
        .count();
    tracing::info!(
        path = %path.display(),
        errors,
        warnings = active.len() - errors,
        "code-check: findings queued"
    );
    ledger.pending.insert(
        path,
        PendingFile {
            workspace_root,
            entries: active,
        },
    );
}

/// The file was edited again: drop pending findings from the previous
/// version so a stale notice cannot outlive the fix attempt. The delivered
/// fingerprint stays, so an unchanged re-publish does not re-notify.
pub fn clear_pending(path: &Path) {
    let path = key(path);
    tracing::debug!(path = %path.display(), "code-check: stale pending cleared on edit");
    LEDGER
        .lock()
        .expect("push ledger poisoned")
        .pending
        .remove(&path);
}

/// The LSP manager's publish hook: relay every server answer (empty ones
/// included) into the ledger under `workspace_root`.
pub fn publish_hook(workspace_root: PathBuf) -> code_intel::lsp::PublishHook {
    std::sync::Arc::new(move |path: &Path, entries: &[DiagnosticEntry]| {
        publish(path, entries, &workspace_root);
    })
}

/// Drain pending findings into one model-facing notice, one-shot. Returns
/// `None` when nothing new is pending. `leg` names the delivery band
/// (`hint-band` / `turn-end` / `late`) for the delivery log line.
pub fn take_line(leg: &str) -> Option<String> {
    let mut ledger = LEDGER.lock().expect("push ledger poisoned");
    let pending = std::mem::take(&mut ledger.pending);
    let mut fresh: Vec<(PathBuf, PendingFile)> = Vec::new();
    for (path, file) in pending {
        if ledger.last_delivered.get(&path) == Some(&file.entries) {
            continue;
        }
        fresh.push((path, file));
    }
    if fresh.is_empty() {
        return None;
    }
    let line = format_line(&fresh);
    for (path, file) in fresh {
        ledger.last_delivered.insert(path, file.entries);
    }
    drop(ledger);
    tracing::info!(leg, notice = %line, "code-check: notice delivered");
    Some(line)
}

fn severity_label(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Information => "info",
        Severity::Hint => "hint",
    }
}

fn clip(message: &str, max_chars: usize) -> String {
    if message.chars().count() <= max_chars {
        return message.to_string();
    }
    let mut out: String = message.chars().take(max_chars).collect();
    out.push('…');
    out
}

/// Render the coalesced notice: totals first, then up to [`MAX_LINES`]
/// `file:line:col  code  message` rows under a hard character budget. Never
/// names a tool or language server — the model only sees a code check.
fn format_line(files: &[(PathBuf, PendingFile)]) -> String {
    let mut errors = 0usize;
    let mut warnings = 0usize;
    let mut rows = Vec::new();
    for (path, file) in files {
        let rel = path
            .strip_prefix(&file.workspace_root)
            .unwrap_or(path)
            .display();
        for entry in &file.entries {
            match entry.severity {
                Severity::Error => errors += 1,
                Severity::Warning => warnings += 1,
                Severity::Information | Severity::Hint => continue,
            }
            let code = entry
                .code
                .clone()
                .unwrap_or_else(|| severity_label(entry.severity).to_string());
            rows.push(format!(
                "  {rel}:{}:{}  {code}  {}",
                entry.line,
                entry.column,
                clip(&entry.message, MAX_MESSAGE_CHARS)
            ));
        }
    }

    let mut counts = Vec::new();
    if errors > 0 {
        counts.push(format!("{errors} error(s)"));
    }
    if warnings > 0 {
        counts.push(format!("{warnings} warning(s)"));
    }
    let counts = counts.join(", ");

    let mut out = if files.len() == 1 {
        let rel = files[0]
            .0
            .strip_prefix(&files[0].1.workspace_root)
            .unwrap_or(&files[0].0)
            .display();
        format!("Code check: {counts} in `{rel}`:")
    } else {
        format!("Code check: {counts} in {} files:", files.len())
    };

    let total_rows = rows.len();
    let mut shown = 0usize;
    for row in rows {
        if shown >= MAX_LINES || out.chars().count() + row.chars().count() + 1 > MAX_CHARS {
            break;
        }
        out.push('\n');
        out.push_str(&row);
        shown += 1;
    }
    if shown < total_rows {
        out.push_str(&format!("\n  ...(+{} more)", total_rows - shown));
    }
    out
}

const NOTICE_HEADER: &str = "This is not user input - it is a late code-check notice.";

/// The delivery fallback: a text-only turn end gets a follow-up message, and
/// a publish that lands after the turn ended is folded into the next
/// request's system context (request-local, one-shot).
pub struct PushRescueMiddleware;

impl PushRescueMiddleware {
    pub fn new() -> Self {
        Self
    }
}

impl Default for PushRescueMiddleware {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl agent_base::Middleware for PushRescueMiddleware {
    async fn on_pre_llm(&self, ctx: &mut agent_base::PreLlmCtx) -> agent_base::AgentResult<()> {
        let Some(line) = take_line("late") else {
            return Ok(());
        };
        // Prompt-cache discipline: the notice is volatile, so it appends at
        // the tail as an ephemeral (request-local) message. Writing it into
        // the system prompt would move the head of the cached prefix and
        // re-bill the whole conversation for one notice.
        let notice = format!("## Code check notice\n\n{NOTICE_HEADER}\n{line}");
        ctx.messages
            .push(agent_base::ChatMessage::user_ephemeral(notice));
        Ok(())
    }

    async fn on_post_llm(&self, ctx: &mut agent_base::PostLlmCtx) -> agent_base::AgentResult<()> {
        // A turn still carrying (or truncated mid-) tool intent is not an
        // end — the hint band gets its chance on the next tool result.
        if ctx.has_action_intent() || ctx.follow_up_message.is_some() {
            return Ok(());
        }
        if let Some(line) = take_line("turn-end") {
            ctx.follow_up_message = Some(format!("[code-check] {NOTICE_HEADER}\n{line}"));
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn test_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut ledger = LEDGER.lock().expect("push ledger poisoned");
    ledger.pending.clear();
    ledger.last_delivered.clear();
    drop(ledger);
    guard
}

#[cfg(test)]
mod tests {
    // The store tests serialize on `test_guard`'s lock so the shared ledger
    // cannot interleave between tests.
    #![allow(clippy::await_holding_lock)]
    use super::*;
    use agent_base::{
        Action, ActionFormat, FinishReason, Middleware, ParseOutcome, PostLlmCtx, PreLlmCtx,
        SessionId,
    };

    fn entry(severity: Severity, line: u32, message: &str) -> DiagnosticEntry {
        DiagnosticEntry {
            severity,
            line,
            column: 1,
            message: message.to_string(),
            code: None,
        }
    }

    fn err(line: u32, message: &str) -> DiagnosticEntry {
        entry(Severity::Error, line, message)
    }

    fn warn(line: u32, message: &str) -> DiagnosticEntry {
        entry(Severity::Warning, line, message)
    }

    fn ctx(actions: Vec<Action>) -> PostLlmCtx {
        PostLlmCtx {
            session_id: SessionId::new(1),
            full_text: String::new(),
            parse: if actions.is_empty() {
                ParseOutcome::Empty
            } else {
                ParseOutcome::Actions(actions)
            },
            available_tools: vec![],
            turn_count: 1,
            total_actions: 0,
            nudge_count: 0,
            turn_actions: 0,
            skip_push: false,
            follow_up_message: None,
            finish_reason: FinishReason::Stop,
        }
    }

    fn action() -> Action {
        Action {
            id: "c1".to_string(),
            name: "Read".to_string(),
            args: serde_json::json!({"path": "src/lib.rs"}),
            identity: String::new(),
            format: ActionFormat::ToolCall,
        }
    }

    fn pre_ctx() -> PreLlmCtx {
        PreLlmCtx {
            session_id: SessionId::new(1),
            messages: vec![
                agent_base::ChatMessage::system("You are phimint."),
                agent_base::ChatMessage::user("continue"),
            ],
            tools: Vec::new(),
            emit_fn: None,
            turn_count: 1,
            max_turns: 8,
        }
    }

    /// protects: one file's findings coalesce into one notice with the
    /// actual `file:line:col  code  message` rows and true totals. fails_when:
    /// one notice per finding, or the model gets only a bare count.
    #[test]
    fn findings_render_as_one_notice_with_the_actual_rows() {
        let _g = test_guard();
        let root = Path::new("/w");
        publish(
            Path::new("/w/loading.rs"),
            &[
                err(4, "cannot find value `x`"),
                warn(9, "unused variable"),
                entry(Severity::Hint, 1, "hint noise"),
            ],
            root,
        );
        let line = take_line("test").expect("the batch must deliver");
        assert!(
            line.contains("Code check: 1 error(s), 1 warning(s) in `loading.rs`:"),
            "{line}"
        );
        assert!(
            line.contains("loading.rs:4:1  error  cannot find value `x`"),
            "{line}"
        );
        assert!(
            line.contains("loading.rs:9:1  warning  unused variable"),
            "{line}"
        );
        assert!(!line.contains("hint noise"), "hints stay out: {line}");
        assert!(
            !line.contains("Diagnostics") && !line.contains("LSP"),
            "{line}"
        );
        assert!(take_line("test").is_none(), "one batch, one line");
    }

    /// protects: the echo suppression (negative probe, both teeth) — a
    /// re-publish wave with identical entries must not re-deliver, while a
    /// changed answer always delivers. fails_when: the notice loops on a
    /// save/re-publish echo, or a real change is swallowed.
    #[test]
    fn an_identical_republish_is_suppressed_and_changed_findings_deliver() {
        let _g = test_guard();
        let root = Path::new("/w");
        let path = Path::new("/w/a.rs");
        publish(path, &[err(1, "broken")], root);
        assert!(take_line("test").is_some(), "the first answer delivers");
        publish(path, &[err(1, "broken")], root);
        assert!(take_line("test").is_none(), "the echo must not re-deliver");
        publish(path, &[err(2, "still broken")], root);
        assert!(take_line("test").is_some(), "changed findings must deliver");
    }

    /// protects: clean answers retract stale pending findings and clear the
    /// delivered fingerprint, so fixing a file cancels its queued notice and
    /// a later regression delivers again. fails_when: a fixed file's old
    /// error still reaches the model, or a re-broken file stays silent.
    #[test]
    fn a_clean_answer_retracts_pending_and_allows_a_later_rereport() {
        let _g = test_guard();
        let root = Path::new("/w");
        let path = Path::new("/w/a.rs");
        publish(path, &[err(1, "broken")], root);
        publish(path, &[], root);
        assert!(
            take_line("test").is_none(),
            "clean answer retracts the pending notice"
        );

        publish(path, &[err(1, "broken")], root);
        assert!(
            take_line("test").is_some(),
            "the first delivery clears the echo key"
        );
        assert!(take_line("test").is_none());
        publish(path, &[], root);
        publish(path, &[err(1, "broken")], root);
        assert!(
            take_line("test").is_some(),
            "a clean answer resets the fingerprint so a regression delivers"
        );
    }

    /// protects: an edit clears pending findings from the previous version,
    /// while the delivered fingerprint suppresses an unchanged echo.
    #[test]
    fn edit_clears_stale_pending_without_rea_alerting_the_same_findings() {
        let _g = test_guard();
        let root = Path::new("/w");
        let path = Path::new("/w/a.rs");
        publish(path, &[err(1, "old error")], root);
        clear_pending(path);
        assert!(
            take_line("test").is_none(),
            "the edit retracts the stale notice"
        );

        publish(path, &[err(1, "old error")], root);
        assert!(take_line("test").is_some(), "after a real delivery...");
        publish(path, &[err(1, "old error")], root);
        assert!(
            take_line("test").is_none(),
            "...the same wave stays suppressed"
        );
    }

    /// protects: multiple files share one notice with per-file relative rows
    /// and a combined header. fails_when: one notice per file or absolute
    /// paths leak into the prompt.
    #[test]
    fn multiple_files_coalesce_into_one_relative_notice() {
        let _g = test_guard();
        let root = Path::new("/w");
        publish(Path::new("/w/a.rs"), &[err(1, "first")], root);
        publish(Path::new("/w/src/b.rs"), &[warn(3, "second")], root);
        let line = take_line("test").expect("two files deliver together");
        assert!(
            line.contains("Code check: 1 error(s), 1 warning(s) in 2 files:"),
            "{line}"
        );
        assert!(line.contains("a.rs:1:1"), "{line}");
        assert!(line.contains("src/b.rs:3:1"), "{line}");
        assert!(
            !line.contains("/w/"),
            "paths are workspace-relative: {line}"
        );
    }

    /// protects: the notice is bounded — true totals stay in the header while
    /// the row list caps at MAX_LINES with an honest remainder marker.
    #[test]
    fn a_huge_diagnostic_set_is_bounded_with_honest_totals() {
        let _g = test_guard();
        let entries: Vec<_> = (1..=12).map(|i| err(i, "bad")).collect();
        publish(Path::new("/w/a.rs"), &entries, Path::new("/w"));
        let line = take_line("test").expect("deliver");
        assert!(line.contains("12 error(s)"), "{line}");
        assert!(line.contains("...(+4 more)"), "{line}");
        assert_eq!(line.matches("a.rs:").count(), MAX_LINES, "{line}");
        assert!(line.chars().count() <= MAX_CHARS + 64, "{line}");
    }

    /// protects: one document has one ledger key no matter which alias reports
    /// it (macOS `/tmp` ↔ `/private/tmp` style symlinks). fails_when: the same
    /// file queues twice under two keys, or an edit through one alias leaves
    /// the other's stale pending alive.
    #[cfg(unix)]
    #[test]
    fn symlink_aliases_of_one_file_share_one_ledger_key() {
        let _g = test_guard();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("phimint-push-alias-{nonce}"));
        let real = dir.join("real");
        let alias = dir.join("alias");
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        std::fs::write(real.join("a.rs"), "x").unwrap();

        // Both aliases queue as one file: one coalesced notice, relative path.
        publish(&real.join("a.rs"), &[err(1, "broken")], &real);
        let line = take_line("test").expect("delivers once");
        assert!(line.contains("in `a.rs`"), "{line}");
        assert!(!line.contains("2 files"), "{line}");

        // An echo through the alias stays suppressed ...
        publish(&alias.join("a.rs"), &[err(1, "broken")], &real);
        assert!(take_line("test").is_none(), "alias echo suppressed");

        // ... and an edit through the alias clears the real path's pending.
        publish(&real.join("a.rs"), &[err(2, "worse")], &real);
        clear_pending(&alias.join("a.rs"));
        assert!(take_line("test").is_none(), "one key, one retraction");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// protects: the LSP manager's hook is the real ingress — entries land
    /// in the ledger under the captured workspace root, and an empty server
    /// answer retracts a pending notice. fails_when: the hook drops findings
    /// or ignores the clean answer.
    #[test]
    fn publish_hook_feeds_the_ledger_and_empty_answers_retract() {
        let _g = test_guard();
        let hook = publish_hook(PathBuf::from("/w"));
        let path = Path::new("/w/src/a.rs");
        hook(path, &[err(2, "bad")]);
        let line = take_line("test").expect("the hook queues the findings");
        assert!(line.contains("src/a.rs:2:1  error  bad"), "{line}");

        hook(path, &[err(3, "worse")]);
        hook(path, &[]);
        assert!(
            take_line("test").is_none(),
            "the clean answer retracts the pending notice"
        );
    }

    /// protects: info/hint-only answers never queue anything — no attention
    /// spent on non-actionable noise.
    #[test]
    fn non_actionable_entries_stay_silent() {
        let _g = test_guard();
        publish(
            Path::new("/w/a.rs"),
            &[
                entry(Severity::Information, 1, "info"),
                entry(Severity::Hint, 2, "hint"),
            ],
            Path::new("/w"),
        );
        assert!(take_line("test").is_none());
    }

    /// protects: the turn-end fallback — a text-only turn end carries the
    /// notice as a self-identifying follow-up when no tool call came to carry
    /// the hint, once per batch. fails_when: the findings reach only the
    /// screen, or the rescue forces turns in a loop.
    #[tokio::test]
    async fn a_text_only_turn_end_rescues_once() {
        let _g = test_guard();
        publish(Path::new("/w/a.rs"), &[err(2, "broken")], Path::new("/w"));
        let mw = PushRescueMiddleware::new();
        let mut c = ctx(vec![]);
        mw.on_post_llm(&mut c).await.unwrap();
        let follow = c
            .follow_up_message
            .expect("the turn end carries the notice");
        assert!(follow.contains("[code-check]"), "{follow}");
        assert!(follow.contains("a.rs:2:1"), "{follow}");

        let mut again = ctx(vec![]);
        mw.on_post_llm(&mut again).await.unwrap();
        assert!(again.follow_up_message.is_none(), "one batch, one rescue");
    }

    /// protects: an action turn keeps the slot open for the hint band — the
    /// rescue never steals the follow_up from tool continuation.
    #[tokio::test]
    async fn an_action_turn_leaves_the_notice_for_the_hint_band() {
        let _g = test_guard();
        publish(Path::new("/w/a.rs"), &[err(2, "broken")], Path::new("/w"));
        let mw = PushRescueMiddleware::new();
        let mut c = ctx(vec![action()]);
        mw.on_post_llm(&mut c).await.unwrap();
        assert!(c.follow_up_message.is_none());
        assert!(
            take_line("test").is_some(),
            "the pending notice survives for the hint band"
        );
    }

    /// protects: late delivery — a publish arriving after the turn ended is
    /// appended to the request tail as an ephemeral message, one-shot, with
    /// no invented user turn and no edit to the system prompt (prompt-cache
    /// discipline). fails_when: the notice rewrites the system block, sits
    /// pending forever, or repeats.
    #[tokio::test]
    async fn a_late_publish_reaches_the_next_request_tail_context() {
        let _g = test_guard();
        publish(Path::new("/w/a.rs"), &[err(5, "late")], Path::new("/w"));
        let mw = PushRescueMiddleware::new();
        let mut c = pre_ctx();
        mw.on_pre_llm(&mut c).await.unwrap();
        let agent_base::ChatMessage::System { content, .. } = &c.messages[0] else {
            panic!("system stays first: {:?}", c.messages);
        };
        assert_eq!(
            content, "You are phimint.",
            "the system prompt must stay byte-identical"
        );
        assert_eq!(c.messages.len(), 3, "notice appended at the tail");
        let agent_base::ChatMessage::User {
            content, ephemeral, ..
        } = c.messages.last().unwrap()
        else {
            panic!("tail is a user message: {:?}", c.messages);
        };
        assert!(*ephemeral, "the notice is request-local");
        assert!(content.contains("## Code check notice"), "{content}");
        assert!(content.contains("a.rs:5:1"), "{content}");

        let mut next = pre_ctx();
        mw.on_pre_llm(&mut next).await.unwrap();
        assert_eq!(next.messages.len(), 2, "one-shot: no notice next time");
    }
}
