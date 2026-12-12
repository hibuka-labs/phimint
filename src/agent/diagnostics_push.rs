//! The diagnostics-push ledger (tool-adjustment-design §3.7 推送层): the
//! false-clean rescue, delivered where the model can act on it.
//!
//! `publishDiagnostics` routinely lands *after* the edit tool returned (LSP
//! analysis lags edits), so the findings never appear in any tool result.
//! The publish hook pushes one entry per file here; entries coalesce into
//! one rescue line per batch, delivered twice over:
//!
//! - **hint band** — the next tool call's result tail ([`take_line`] from
//!   `TriggerPolicy::after_call_hint`): in-band, persisted, model-visible.
//! - **turn end** — a text-only turn end with no tool call to carry the
//!   hint gets the line as a `follow_up_message` ([`PushRescueMiddleware`]).
//!
//! Delivery is one-shot and content-addressed: an identical re-publish wave
//! (the `diagnostics` tool's own `didSave` echo) is suppressed, so the
//! rescue can never loop on itself. Genuinely changed findings always
//! deliver. The line orders `diagnostics` only while the name is on the
//! wire (`actionable`), so a face that cannot act is never told to.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The coalescing batch: one entry per file carrying the max problem count
/// seen since the last delivery, plus the `actionable` verdict (any push of
/// the batch may set it).
#[derive(Default)]
struct Batch {
    counts: BTreeMap<PathBuf, usize>,
    actionable: bool,
}

/// The ledger: the pending batch and the map the last delivery carried
/// (the echo-suppression key).
#[derive(Default)]
struct Ledger {
    pending: Batch,
    last_delivered: Option<BTreeMap<PathBuf, usize>>,
}

static LEDGER: Mutex<Ledger> = Mutex::new(Ledger {
    pending: Batch {
        counts: BTreeMap::new(),
        actionable: false,
    },
    last_delivered: None,
});

/// Queue one publish: the batch takes the max count per file, and one
/// actionable push makes the whole batch actionable. Called from the LSP
/// driver thread — cheap, no allocation beyond the map entry.
pub fn push(path: &Path, count: usize, actionable: bool) {
    let mut ledger = LEDGER.lock().expect("push ledger poisoned");
    let entry = ledger.pending.counts.entry(path.to_path_buf()).or_default();
    *entry = (*entry).max(count);
    ledger.pending.actionable |= actionable;
}

/// Drain the pending batch into its rescue line, one-shot. Returns `None`
/// when nothing is pending — or when the batch is byte-identical to what
/// the last delivery carried (the re-publish echo; suppressed so the
/// rescue cannot loop).
pub fn take_line() -> Option<String> {
    let mut ledger = LEDGER.lock().expect("push ledger poisoned");
    let pending = std::mem::take(&mut ledger.pending);
    if pending.counts.is_empty() {
        return None;
    }
    if ledger.last_delivered.as_ref() == Some(&pending.counts) {
        return None; // the echo of what the model already has.
    }
    let line = format_line(&pending.counts, pending.actionable);
    ledger.last_delivered = Some(pending.counts);
    Some(line)
}

/// The rescue line: totals first, up to three file names, the rest counted.
/// The `diagnostics` instruction only rides when the name is on the wire.
fn format_line(counts: &BTreeMap<PathBuf, usize>, actionable: bool) -> String {
    let total: usize = counts.values().sum();
    let names: Vec<String> = counts
        .keys()
        .take(3)
        .map(|p| {
            p.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string())
        })
        .collect();
    let mut files = names.join("`, `");
    if counts.len() > 3 {
        files.push_str(&format!("`, +{} more", counts.len() - 3));
    }
    let files = format!("`{files}`");
    let instruct = if actionable {
        " — run `diagnostics` for the full picture (LSP publish; it may lag the edit)."
    } else {
        " (LSP publish; it may lag the edit)."
    };
    format!("Diagnostics push: {total} problem(s) in {files} arrived after the edit{instruct}")
}

/// The turn-end rescue (the fallback leg): a text-only turn end — no tool
/// call left to carry the hint — injects the rescue line as a
/// `follow_up_message`, so late findings reach the model instead of only
/// the screen. Advice, never a hijack: an `auto-continue` / wrap-up nudge
/// already holding the slot keeps it, and the echo suppression above keeps
/// the rescue itself from looping.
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
    async fn on_post_llm(&self, ctx: &mut agent_base::PostLlmCtx) -> agent_base::AgentResult<()> {
        // A turn still carrying (or truncated mid-) tool intent is not an
        // end — the hint band gets its chance on the next tool result.
        if ctx.has_action_intent() || ctx.follow_up_message.is_some() {
            return Ok(());
        }
        if let Some(line) = take_line() {
            ctx.follow_up_message = Some(format!(
                "[diagnostics-push] This is not user input - it is a late-findings notice.\n{line}"
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn test_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Every store test starts from a clean ledger — leftovers from a
    // previous test would merge into its batch.
    let mut ledger = LEDGER.lock().expect("push ledger poisoned");
    *ledger = Ledger::default();
    drop(ledger);
    guard
}

#[cfg(test)]
mod tests {
    // The store tests serialize on `test_guard`'s lock so the shared ledger
    // cannot interleave between tests; holding it across the middleware's
    // await is the point (the lock is never re-entered across that await —
    // the middleware only takes the ledger itself, briefly).
    #![allow(clippy::await_holding_lock)]
    use super::*;
    use agent_base::{
        Action, ActionFormat, FinishReason, Middleware, ParseOutcome, PostLlmCtx, SessionId,
    };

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
            name: "read_file".to_string(),
            args: serde_json::json!({"path": "src/lib.rs"}),
            identity: String::new(),
            format: ActionFormat::ToolCall,
        }
    }

    /// protects: coalescing — publishes for one file merge into one rescue
    /// line carrying the max count, one-shot. fails_when: every publish
    /// makes its own line (the screen-spam bug) or the count drifts to the
    /// last instead of the max. why_new=the delivery leg is new.
    #[test]
    fn publishes_for_one_file_coalesce_to_one_max_count_line() {
        let _g = test_guard();
        push(Path::new("/w/loading.rs"), 2, true);
        push(Path::new("/w/loading.rs"), 4, true);
        let line = take_line().expect("the batch must deliver");
        assert!(line.contains("loading.rs"), "{line}");
        assert!(line.contains("4 problem(s)"), "{line}");
        assert!(line.contains("run `diagnostics`"), "{line}");
        assert!(take_line().is_none(), "one batch, one line");
    }

    /// protects: the batch summary — many files collapse to one line naming
    /// the first three and counting the rest, totals summing the per-file
    /// maxima. fails_when: one line per file (screen spam).
    #[test]
    fn a_batch_names_up_to_three_files_and_counts_the_rest() {
        let _g = test_guard();
        for (i, name) in ["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"].iter().enumerate() {
            push(&Path::new("/w").join(name), i + 1, true);
        }
        let line = take_line().expect("the batch must deliver");
        assert!(
            line.contains("a.rs") && line.contains("b.rs") && line.contains("c.rs"),
            "{line}"
        );
        assert!(!line.contains("d.rs"), "the list caps at three: {line}");
        assert!(line.contains("+2 more"), "{line}");
        assert!(
            line.contains("15 problem(s)"),
            "totals sum the maxima: {line}"
        );
    }

    /// protects: the echo suppression (negative probe, both teeth) — a
    /// re-publish wave with identical findings must not re-deliver, while
    /// genuinely changed findings always deliver. fails_when: the rescue
    /// loops on every re-publish wave (the diagnostics tool's own didSave
    /// echo), or a real change is swallowed.
    #[test]
    fn an_identical_republish_wave_is_suppressed_and_new_findings_are_not() {
        let _g = test_guard();
        push(Path::new("/w/a.rs"), 2, true);
        assert!(take_line().is_some(), "the first wave delivers");
        push(Path::new("/w/a.rs"), 2, true);
        assert!(take_line().is_none(), "the echo must not re-deliver");
        push(Path::new("/w/a.rs"), 3, true);
        assert!(take_line().is_some(), "changed findings must deliver");
    }

    /// protects: the instruction only rides when the face can act on it —
    /// a batch pushed while `diagnostics` is off the wire must not order
    /// the model to run it. fails_when: the line names a tool the face
    /// cannot call. why_new=the actionable gate is part of the new leg.
    #[test]
    fn a_line_without_the_tool_never_orders_the_tool() {
        let _g = test_guard();
        push(Path::new("/w/a.rs"), 1, false);
        let line = take_line().expect("the batch must deliver");
        assert!(!line.contains("run `diagnostics`"), "{line}");
        assert!(line.contains("a.rs"), "{line}");
    }

    /// protects: the batch verdict is an OR — one actionable push makes the
    /// batch actionable. fails_when: a later non-actionable push dilutes it.
    #[test]
    fn one_actionable_push_makes_the_batch_actionable() {
        let _g = test_guard();
        push(Path::new("/w/a.rs"), 1, false);
        push(Path::new("/w/b.rs"), 1, true);
        let line = take_line().expect("the batch must deliver");
        assert!(line.contains("run `diagnostics`"), "{line}");
    }

    /// protects: the turn-end fallback — a text-only turn end carries the
    /// rescue to the model as a self-identifying follow-up when no tool call
    /// came to carry the hint, once per batch. fails_when: the findings
    /// reach only the screen again (the display-only bug), or the rescue
    /// forces turns in a loop.
    #[tokio::test]
    async fn a_text_only_turn_end_rescues_once() {
        let _g = test_guard();
        push(Path::new("/w/a.rs"), 2, true);
        let mut c = ctx(vec![]);
        PushRescueMiddleware::new()
            .on_post_llm(&mut c)
            .await
            .unwrap();
        let msg = c.follow_up_message.expect("a turn end must rescue");
        assert!(msg.contains("a.rs"), "{msg}");
        assert!(msg.contains("not user input"), "{msg}");
        push(Path::new("/w/a.rs"), 2, true);
        let mut echo = ctx(vec![]);
        PushRescueMiddleware::new()
            .on_post_llm(&mut echo)
            .await
            .unwrap();
        assert!(echo.follow_up_message.is_none(), "the echo must not rescue");
    }

    /// protects: a turn still carrying tool intent leaves the batch to the
    /// hint band — the rescue must not force an extra turn while the model
    /// is acting. fails_when: the fallback hijacks live turns.
    #[tokio::test]
    async fn a_turn_with_tool_intent_does_not_force_a_turn() {
        let _g = test_guard();
        push(Path::new("/w/a.rs"), 2, true);
        let mut c = ctx(vec![action()]);
        PushRescueMiddleware::new()
            .on_post_llm(&mut c)
            .await
            .unwrap();
        assert!(
            c.follow_up_message.is_none(),
            "the hint band gets its chance"
        );
    }

    /// protects: advice, never a hijack — a nudge already holding the slot
    /// (auto-continue on truncation, wrap-up) keeps it. fails_when: the
    /// rescue overwrites another middleware's turn.
    #[tokio::test]
    async fn an_existing_nudge_is_never_overwritten() {
        let _g = test_guard();
        push(Path::new("/w/a.rs"), 2, true);
        let mut c = ctx(vec![]);
        c.follow_up_message = Some("Please continue.".to_string());
        PushRescueMiddleware::new()
            .on_post_llm(&mut c)
            .await
            .unwrap();
        assert_eq!(c.follow_up_message.as_deref(), Some("Please continue."));
    }
}
