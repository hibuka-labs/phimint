//! `eval_score` — the evals ruler's CLI (dev tooling, never installed).
//!
//! ```
//! cargo run --example eval_score -- score --task evals/tasks/t01 \
//!     --session <session_dir> --workspace <ws>
//! cargo run --example eval_score -- batch --manifest evals/out/parts/<run>.manifest.json \
//!     --out evals/out/<date>.json --date 2026-11-30
//! ```
//!
//! `score` prints one TaskScore JSON (progress feedback for the runner);
//! `batch` re-scores every manifest row and writes the report — one scoring
//! path, so the live report and the offline unit tests exercise the same code.

use std::path::{Path, PathBuf};

use phimint::evals::score::{BatchReport, ManifestEntry, TaskEntry, TaskSpec, score_session};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let run = match args.first().map(String::as_str) {
        Some("score") => cmd_score(&args[1..]),
        Some("batch") => cmd_batch(&args[1..]),
        _ => {
            eprintln!("usage: eval_score score --task <dir> --session <dir> --workspace <dir>");
            eprintln!("       eval_score batch --manifest <file> --out <file> --date <YYYY-MM-DD>");
            std::process::exit(2);
        }
    };
    if let Err(e) = run {
        eprintln!("eval_score: {e}");
        std::process::exit(1);
    }
}

/// Tiny flag reader: `--key value` pairs.
fn flags(args: &[String]) -> std::collections::HashMap<&str, &str> {
    let mut out = std::collections::HashMap::new();
    let mut i = 0;
    while i + 1 < args.len() {
        if let Some(key) = args[i].strip_prefix("--") {
            out.insert(key, args[i + 1].as_str());
        }
        i += 2;
    }
    out
}

fn need<'a>(
    map: &std::collections::HashMap<&'a str, &'a str>,
    key: &str,
) -> Result<&'a str, String> {
    map.get(key)
        .copied()
        .ok_or_else(|| format!("missing --{key}"))
}

fn cmd_score(args: &[String]) -> Result<(), String> {
    let f = flags(args);
    let (task, session, ws) = (
        need(&f, "task")?,
        need(&f, "session")?,
        need(&f, "workspace")?,
    );
    let spec = TaskSpec::load(Path::new(task)).map_err(|e| format!("task {task}: {e}"))?;
    let score = score_session(&spec, Path::new(session), Path::new(ws), Path::new(task))
        .map_err(|e| format!("score {task}: {e}"))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&score).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn cmd_batch(args: &[String]) -> Result<(), String> {
    let f = flags(args);
    let (manifest, out, date) = (need(&f, "manifest")?, need(&f, "out")?, need(&f, "date")?);
    let text = std::fs::read_to_string(manifest).map_err(|e| format!("{manifest}: {e}"))?;
    let rows: Vec<ManifestEntry> =
        serde_json::from_str(&text).map_err(|e| format!("{manifest}: {e}"))?;

    let mut entries = Vec::new();
    for row in rows {
        let task_dir = PathBuf::from(&row.task_dir);
        let spec = TaskSpec::load(&task_dir).map_err(|e| format!("{}: {e}", row.task_dir))?;
        let score = score_session(
            &spec,
            Path::new(&row.session_dir),
            Path::new(&row.workspace),
            &task_dir,
        )
        .map_err(|e| format!("{}: {e}", row.id))?;
        entries.push(TaskEntry {
            score,
            session_dir: row.session_dir,
            duration_s: row.duration_s,
            timed_out: row.timed_out,
        });
    }

    let report = BatchReport::build(date, entries);
    if let Some(parent) = Path::new(out).parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let body = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(out, body).map_err(|e| format!("{out}: {e}"))?;
    let s = &report.summary;
    eprintln!(
        "eval_score: {} tasks -> {out}  pass_rate={:.2} over_budget_rate={:.2} violation_rate={:.2}",
        s.n, s.pass_rate, s.over_budget_rate, s.violation_rate
    );
    Ok(())
}
