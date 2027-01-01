//! Session-level cell metrics aggregation for `SessionMetrics.custom`.
//!
//! Reads the session's `cell_metrics*.jsonl` streams (the observability Task
//! 1.1 produces) and folds them into one `cells` object — the answer to
//! "did the code road earn its keep this session", next to the token and
//! tool numbers `session_metrics.json` already carries. Read at snapshot
//! time (the `session_custom` seam), so no live wiring crosses the code
//! road: the files on disk are the single source of truth.

use serde_json::{Value, json};
use std::path::Path;

/// Fold every `cell_metrics*.jsonl` in `session_dir` into `{"cells": {...}}`
/// — `{}` when the session never mounted a code road.
pub fn session_snapshot(session_dir: &Path) -> Value {
    let mut agg = Agg::default();
    let Ok(entries) = std::fs::read_dir(session_dir) else {
        return json!({});
    };
    let mut names: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with("cell_metrics") && name.ends_with(".jsonl")
        })
        .collect();
    names.sort();
    for path in names {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines() {
            if let Ok(row) = serde_json::from_str::<Value>(line) {
                agg.feed(&row);
            }
        }
    }
    agg.into_value()
}

#[derive(Default)]
struct Agg {
    steps: u64,
    errors: u64,
    timeouts: u64,
    policy_holds: u64,
    session_resets: u64,
    worker_errors: u64,
    truncated_steps: u64,
    worker_lost: u64,
    worker_respawns: u64,
    step_ms_total: u64,
    step_ms: Vec<u64>,
}

impl Agg {
    fn feed(&mut self, row: &Value) {
        match row["kind"].as_str() {
            Some("step") => {
                self.steps += 1;
                self.step_ms_total += row["duration_ms"].as_u64().unwrap_or(0);
                self.step_ms.push(row["duration_ms"].as_u64().unwrap_or(0));
                if row["truncated"].as_bool().unwrap_or(false) {
                    self.truncated_steps += 1;
                }
                match row["status"].as_str() {
                    Some("cell_error") | Some("compile_error") => self.errors += 1,
                    Some("timeout") => self.timeouts += 1,
                    Some("policy_hold") => self.policy_holds += 1,
                    Some("session_reset") => self.session_resets += 1,
                    Some("worker_error") | Some("journal") => self.worker_errors += 1,
                    _ => {}
                }
            }
            Some("worker") => match row["event"].as_str() {
                Some("lost") => self.worker_lost += 1,
                Some("up") if row["respawn"].as_bool().unwrap_or(false) => {
                    self.worker_respawns += 1;
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn into_value(self) -> Value {
        if self.steps == 0 && self.worker_lost == 0 && self.worker_respawns == 0 {
            return json!({});
        }
        let mut sorted = self.step_ms.clone();
        sorted.sort_unstable();
        // Nearest-rank p95: with two samples it reads the max (the plan's
        // conservative 口径), with one it reads the only value.
        let p95 = if sorted.is_empty() {
            0
        } else {
            let idx = (sorted.len() * 95).div_ceil(100).saturating_sub(1);
            sorted[idx]
        };
        json!({
            "cells": {
                "steps": self.steps,
                "errors": self.errors,
                "timeouts": self.timeouts,
                "policy_holds": self.policy_holds,
                "session_resets": self.session_resets,
                "worker_errors": self.worker_errors,
                "truncated_steps": self.truncated_steps,
                "worker_lost": self.worker_lost,
                "worker_respawns": self.worker_respawns,
                "step_ms_total": self.step_ms_total,
                "p95_ms": p95,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_aggregates_cell_metrics_rows() {
        let dir = std::env::temp_dir().join(format!("phimint-cellstats-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("cell_metrics.jsonl"),
            concat!(
                r#"{"kind":"step","time_ms":1,"time":"t","road":"tool","step_index":1,"cell_count":1,"duration_ms":100,"status":"ok","stdout_bytes":1,"stderr_bytes":0,"truncated":false,"effects_denied":0,"host_calls":2}"#, "\n",
                r#"{"kind":"step","time_ms":2,"time":"t","road":"tool","step_index":2,"cell_count":1,"duration_ms":300,"status":"cell_error","error":{"kind":"ValueError","tail":"x"},"error_index":0,"stdout_bytes":1,"stderr_bytes":0,"truncated":true,"effects_denied":0,"host_calls":0}"#, "\n",
                r#"{"kind":"worker","time_ms":3,"time":"t","road":"tool","event":"lost","reason":"timeout","respawn":false,"runtime":"Python"}"#, "\n",
                r#"{"kind":"worker","time_ms":4,"time":"t","road":"tool","event":"up","respawn":true,"runtime":"Python"}"#, "\n",
            ),
        )
        .unwrap();
        let snap = session_snapshot(&dir);
        assert_eq!(snap["cells"]["steps"], 2);
        assert_eq!(snap["cells"]["errors"], 1);
        assert_eq!(snap["cells"]["truncated_steps"], 1);
        assert_eq!(snap["cells"]["worker_lost"], 1);
        assert_eq!(snap["cells"]["worker_respawns"], 1);
        assert_eq!(snap["cells"]["step_ms_total"], 400);
        assert_eq!(snap["cells"]["p95_ms"], 300);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_of_a_cellless_session_is_empty_object() {
        let dir =
            std::env::temp_dir().join(format!("phimint-cellstats-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let snap = session_snapshot(&dir);
        assert_eq!(snap, serde_json::json!({}));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
