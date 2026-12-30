//! The `!command` local-exec lane (product face): run a human-typed command
//! through the kernel's foreground runner and settle it as an
//! [`ShellFlow::AnswerAndRecord`] — display is the human's copy, record is
//! what the model's history keeps. No model turn, ever.

use std::sync::Arc;

use phi_agent_tui::{CommandFuture, CommandSpec, CommandTrigger, ShellFlow};
use phi_kernel_tools::foreground::{ForegroundEnd, ForegroundOutcome, run_foreground};
use phi_kernel_tools::interaction::PROMPT_QUIET_MS;
use tokio_util::sync::CancellationToken;

#[cfg(test)]
#[path = "bang_tests.rs"]
mod bang_tests;

/// The foreground fuse for a `!` command — the same default as the Shell
/// tool: a human-typed command blocks the lane, so it gets the same leash.
const DEFAULT_TIMEOUT_MS: u64 = 120_000;

/// How much of the output the model's history keeps (chars). The record is a
/// plain user message — an unbounded one poisons the context window.
pub(crate) const RECORD_CAP: usize = 20_000;

/// How much of the output the human's screen keeps (chars). The terminal is
/// the user's own; only a runaway is clipped.
pub(crate) const DISPLAY_CAP: usize = 64_000;

/// The product's bang row: one row owns the whole `!` channel (whole-rest
/// payload — see [`CommandTrigger::Bang`]). Typed-only; runs the moment it is
/// typed (`mid_turn`), answering through the lane's non-settling line.
pub(crate) fn bang_row() -> CommandSpec {
    CommandSpec {
        name: "!".to_string(),
        trigger: CommandTrigger::Bang,
        help: "!command — run it locally, show the output (the model sees it too)".to_string(),
        in_picker: false,
        action: Arc::new(|input: String| {
            Box::pin(async move { run_bang(&input).await }) as CommandFuture
        }),
        mid_turn: true,
    }
}

/// The action behind `!command`, at the default fuse.
pub(crate) async fn run_bang(input: &str) -> ShellFlow {
    run_bang_at(input, DEFAULT_TIMEOUT_MS).await
}

/// [`run_bang`] with an explicit fuse (the timeout arm's test seam).
pub(crate) async fn run_bang_at(input: &str, timeout_ms: u64) -> ShellFlow {
    let Some(command) = input.trim().strip_prefix('!') else {
        // The dispatcher only offers `!`-prefixed lines; anything else here
        // is a bug on the caller's side, and settles as a note.
        return ShellFlow::Answer("nothing to run".to_string());
    };
    let command = command.trim();
    if command.is_empty() {
        return ShellFlow::Answer(
            "!command runs a shell command — type one after the !, e.g. !ls".to_string(),
        );
    }
    let outcome = run_foreground(
        command,
        None,
        timeout_ms,
        PROMPT_QUIET_MS,
        &CancellationToken::new(),
        |_| {},
    )
    .await;
    let (display, record) = compose(command, timeout_ms, outcome);
    ShellFlow::AnswerAndRecord { display, record }
}

/// The two halves of a finished run: `display` is the human's copy (the
/// output body plus the status tail), `record` is the model's — `$ cmd` and
/// the same body, capped so a runaway cannot poison the context window.
fn compose(command: &str, timeout_ms: u64, outcome: ForegroundOutcome) -> (String, String) {
    let mut body = String::new();
    body.push_str(&outcome.stdout);
    if !outcome.stderr.is_empty() {
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        body.push_str(&outcome.stderr);
    }
    let body = body.trim_end();

    // The status tail: one line naming what happened (both halves carry it).
    let mut status = String::new();
    match &outcome.end {
        ForegroundEnd::Exited => {
            if outcome.exit_code != Some(0) {
                let code = outcome
                    .exit_code
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "killed by signal".to_string());
                status.push_str(&format!("(exit code: {code})"));
            }
        }
        ForegroundEnd::TimedOut { waiting } => {
            status.push_str(&format!("(command timed out after {timeout_ms}ms)"));
            if let Some(block) = waiting {
                status.push('\n');
                status.push_str(block);
            }
        }
        ForegroundEnd::Cancelled => status.push_str("(command cancelled)"),
        ForegroundEnd::WaitingForInput { block } => status.push_str(block),
        ForegroundEnd::SpawnFailed { error } | ForegroundEnd::WaitFailed { error } => {
            status.push_str(&format!("(command failed: {error})"));
        }
    }

    let joined = if body.is_empty() {
        if status.is_empty() {
            "(no output)".to_string()
        } else {
            status
        }
    } else if status.is_empty() {
        body.to_string()
    } else {
        format!("{body}\n{status}")
    };
    let display = cap(&joined, DISPLAY_CAP);
    let record = cap(&format!("$ {command}\n{joined}"), RECORD_CAP);
    (display, record)
}

/// Clip to `max` chars keeping head and tail (a runaway's middle is the least
/// interesting part; the tail is where a failure lives), with a marker in the
/// seam.
fn cap(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let half = max / 2;
    let head: String = s.chars().take(half).collect();
    let tail: String = s.chars().skip(n - half).collect();
    format!("{head}\n... [output truncated] ...\n{tail}")
}
