//! Task spec + per-task and batch scoring — the ruler's readout.
//!
//! Three signals (A-arch-quality.md §3.2):
//!   ① task assertions (`checks`) on the fixture terminal state,
//!   ② tool-call count vs the task's budget,
//!   ③ forbidden-pattern counts (`evals/rules.md`).
//!
//! The batch summary is exactly the three rates the A/B comparison reads:
//! `pass_rate + over_budget_rate + violation_rate`. No composite weighting —
//! the design fixes the readout, and purpose's A/B is a rate comparison.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::evals::calls::{ToolCall, load_session_calls};
use crate::evals::checks::{Check, CheckResult, verify_all};
use crate::evals::rules::{FixtureIndex, count_purpose_violations, count_violations};

/// `task.json` — the fixed task definition.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TaskSpec {
    pub id: String,
    /// The prompt submitted to the agent (single line — the composer's Enter
    /// submits, so prompts carry no newlines).
    pub prompt: String,
    /// Tool-call budget; exceeding it is an "over-budget" (乱调 suspicion).
    pub budget: usize,
    /// Runner wall-clock limit in seconds (not a scoring input).
    #[serde(default = "default_timeout")]
    pub timeout_s: u64,
    /// Terminal-state assertions (signal ①).
    #[serde(default)]
    pub checks: Vec<Check>,
}

fn default_timeout() -> u64 {
    300
}

impl TaskSpec {
    pub fn load(task_dir: &Path) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(task_dir.join("task.json"))?;
        serde_json::from_str(&text)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }
}

/// Per-task readout.
#[derive(Debug, Clone, Serialize)]
pub struct TaskScore {
    pub id: String,
    /// Signal ①: every check passed.
    pub pass: bool,
    pub checks: Vec<CheckResult>,
    /// Signal ②.
    pub tool_calls: usize,
    pub budget: usize,
    pub over_budget: bool,
    /// Signal ③: rule id → violation events (R1–R6).
    pub violations: std::collections::BTreeMap<String, usize>,
    pub violation_events: usize,
    /// Signal ④: purpose-quality rule id → events (R7/R8). Separate
    /// counters: `violation_rate` stays comparable with pre-purpose runs
    /// (the A/B's before-lock scores R1–R6 only).
    pub purpose_violations: std::collections::BTreeMap<String, usize>,
    pub purpose_violation_events: usize,
}

/// Score one recorded session against one task.
///
/// `workspace` is the post-run fixture copy the terminal-state checks read;
/// `task_dir` supplies `task.json`, `fixture/` (pre-run facts for the rules)
/// and `expected/` (pinned files for `FileEqualsExpected`).
pub fn score_task(
    spec: &TaskSpec,
    calls: &[ToolCall],
    workspace: &Path,
    task_dir: &Path,
) -> std::io::Result<TaskScore> {
    let fixture = FixtureIndex::build(&task_dir.join("fixture"), workspace)?;
    let violations = count_violations(calls, &fixture);
    let violation_events = violations.values().sum();
    let purpose_violations = count_purpose_violations(calls);
    let purpose_violation_events = purpose_violations.values().sum();
    let (pass, checks) = verify_all(&spec.checks, workspace, task_dir);
    Ok(TaskScore {
        id: spec.id.clone(),
        pass,
        checks,
        tool_calls: calls.len(),
        budget: spec.budget,
        over_budget: calls.len() > spec.budget,
        violations,
        violation_events,
        purpose_violations,
        purpose_violation_events,
    })
}

/// Score a session directory (its `messages.jsonl`) against a task directory.
pub fn score_session(
    spec: &TaskSpec,
    session_dir: &Path,
    workspace: &Path,
    task_dir: &Path,
) -> std::io::Result<TaskScore> {
    let calls = load_session_calls(session_dir)?;
    score_task(spec, &calls, workspace, task_dir)
}

/// One manifest row (written by `evals/runner.py`, consumed by the `batch`
/// subcommand of `examples/eval_score.rs`).
#[derive(Debug, Clone, Deserialize)]
pub struct ManifestEntry {
    pub id: String,
    pub task_dir: String,
    pub session_dir: String,
    pub workspace: String,
    #[serde(default)]
    pub duration_s: f64,
    #[serde(default)]
    pub timed_out: bool,
}

/// Per-task report row = score + run facts.
#[derive(Debug, Clone, Serialize)]
pub struct TaskEntry {
    #[serde(flatten)]
    pub score: TaskScore,
    pub session_dir: String,
    pub duration_s: f64,
    pub timed_out: bool,
}

/// The three rates plus the raw counters behind them.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub n: usize,
    /// ① tasks whose assertions all passed.
    pub pass_rate: f64,
    /// ② tasks that blew their tool-call budget.
    pub over_budget_rate: f64,
    /// ③ tasks with at least one violation event.
    pub violation_rate: f64,
    pub total_tool_calls: usize,
    pub total_violation_events: usize,
    /// ④ tasks with at least one purpose-quality event.
    pub purpose_violation_rate: f64,
    pub total_purpose_violation_events: usize,
}

/// Batch report — `evals/out/<date>.json`.
#[derive(Debug, Clone, Serialize)]
pub struct BatchReport {
    pub date: String,
    pub generated_at: String,
    pub tasks: Vec<TaskEntry>,
    pub summary: Summary,
}

impl BatchReport {
    pub fn build(date: &str, entries: Vec<TaskEntry>) -> Self {
        let n = entries.len();
        let rate = |hit: usize| if n == 0 { 0.0 } else { hit as f64 / n as f64 };
        let summary = Summary {
            n,
            pass_rate: rate(entries.iter().filter(|e| e.score.pass).count()),
            over_budget_rate: rate(entries.iter().filter(|e| e.score.over_budget).count()),
            violation_rate: rate(
                entries
                    .iter()
                    .filter(|e| e.score.violation_events > 0)
                    .count(),
            ),
            total_tool_calls: entries.iter().map(|e| e.score.tool_calls).sum(),
            total_violation_events: entries.iter().map(|e| e.score.violation_events).sum(),
            purpose_violation_rate: rate(
                entries
                    .iter()
                    .filter(|e| e.score.purpose_violation_events > 0)
                    .count(),
            ),
            total_purpose_violation_events: entries
                .iter()
                .map(|e| e.score.purpose_violation_events)
                .sum(),
        };
        let generated_at = chrono::Utc::now().to_rfc3339();
        Self {
            date: date.to_string(),
            generated_at,
            tasks: entries,
            summary,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pass: bool, over: bool, events: usize) -> TaskEntry {
        TaskEntry {
            score: TaskScore {
                id: "t".into(),
                pass,
                checks: vec![],
                tool_calls: if over { 11 } else { 5 },
                budget: 10,
                over_budget: over,
                violations: std::collections::BTreeMap::new(),
                violation_events: events,
                purpose_violations: std::collections::BTreeMap::new(),
                purpose_violation_events: 0,
            },
            session_dir: "s".into(),
            duration_s: 1.0,
            timed_out: false,
        }
    }

    /// protects: signal ④ never leaks into `violation_rate` (C 域 §3.1 —
    /// the A/B metric must stay comparable with the before-lock, which
    /// scored R1–R6 only). fails_when=a purpose event moves the ③ rate.
    #[test]
    fn purpose_events_never_move_the_violation_rate() {
        let mut e = entry(true, false, 0);
        e.score.purpose_violation_events = 2;
        e.score.purpose_violations =
            std::collections::BTreeMap::from([("R7_purpose_overlong".to_string(), 2)]);
        let report = BatchReport::build("d", vec![e]);
        assert_eq!(report.summary.violation_rate, 0.0, "③ stays clean");
        assert_eq!(
            report.summary.purpose_violation_rate, 1.0,
            "④ counts its own"
        );
        assert_eq!(report.summary.total_purpose_violation_events, 2);
    }

    #[test]
    fn summary_is_the_three_rates_not_a_composite() {
        let report = BatchReport::build(
            "2026-11-30",
            vec![
                entry(true, false, 0),
                entry(false, true, 2),
                entry(true, true, 0),
            ],
        );
        let s = &report.summary;
        assert_eq!(s.n, 3);
        assert!((s.pass_rate - 2.0 / 3.0).abs() < 1e-9);
        assert!((s.over_budget_rate - 2.0 / 3.0).abs() < 1e-9);
        assert!((s.violation_rate - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(s.total_violation_events, 2);
    }
}
