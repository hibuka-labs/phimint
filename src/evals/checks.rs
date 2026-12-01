//! Terminal-state assertions (`fixture 终态检查`) — signal ① of the ruler.
//!
//! Every check is a byte-level fact about the workspace after the run:
//! no process-quality judging, no heuristics. A task is only admitted to the
//! suite if it can express its success this way (scoring discipline,
//! A-arch-quality.md §3.2).
//!
//! Noise carve-out: `__pycache__/`, `*.pyc` and `.DS_Store` are ignored
//! everywhere — a task that runs Python may legally leave bytecode behind.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One terminal-state assertion (task.json `checks` entries).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Check {
    /// Workspace `path` contains `text`.
    FileContains { path: String, text: String },
    /// Workspace `path` does not contain `text`.
    FileNotContains { path: String, text: String },
    /// Workspace `path` exists.
    Exists { path: String },
    /// Workspace `path` does not exist.
    NotExists { path: String },
    /// Workspace `path` is byte-identical to `task_dir/expected/path`.
    FileEqualsExpected { path: String },
    /// Every fixture file outside `allow` is byte-identical in the workspace,
    /// and the workspace carries no new files outside `allow`. An `allow`
    /// entry matches its exact relative path, or any path under it when it
    /// ends with `/`.
    TreeUnchanged {
        #[serde(default)]
        allow: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    pub kind: String,
    pub ok: bool,
    pub detail: String,
}

/// True for files no task assertion may care about.
pub fn is_noise(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name == "__pycache__" || name == ".DS_Store" || name.ends_with(".pyc")
}

/// All non-noise files under `root`, as sorted `a/b.txt` relative paths.
pub fn collect_files(root: &Path) -> std::io::Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    fn walk(base: &Path, dir: &Path, out: &mut BTreeSet<String>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out)?;
            } else if let Ok(rel) = path.strip_prefix(base) {
                let rel = rel.to_string_lossy().replace('\\', "/");
                if !is_noise(&rel) {
                    out.insert(rel);
                }
            }
        }
        Ok(())
    }
    walk(root, root, &mut out)?;
    Ok(out)
}

fn allowed(allow: &[String], rel: &str) -> bool {
    allow.iter().any(|a| {
        if let Some(prefix) = a.strip_suffix('/') {
            rel.starts_with(prefix)
        } else {
            a == rel
        }
    })
}

fn read_lossy(path: &Path) -> String {
    std::fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// Run one check against `workspace`, with `task_dir` supplying `expected/`.
pub fn verify(check: &Check, workspace: &Path, task_dir: &Path) -> CheckResult {
    let kind = serde_json::to_value(check)
        .ok()
        .and_then(|v| v.get("kind").and_then(Value::as_str).map(String::from))
        .unwrap_or_default();
    let (ok, detail) = match check {
        Check::FileContains { path, text } => {
            let body = read_lossy(&workspace.join(path));
            (
                body.contains(text.as_str()),
                format!("{path}: expected to contain {text:?}"),
            )
        }
        Check::FileNotContains { path, text } => {
            let body = read_lossy(&workspace.join(path));
            (
                !body.contains(text.as_str()),
                format!("{path}: expected NOT to contain {text:?}"),
            )
        }
        Check::Exists { path } => (
            workspace.join(path).exists(),
            format!("{path}: expected to exist"),
        ),
        Check::NotExists { path } => (
            !workspace.join(path).exists(),
            format!("{path}: expected NOT to exist"),
        ),
        Check::FileEqualsExpected { path } => {
            let got = std::fs::read(workspace.join(path));
            let want = std::fs::read(task_dir.join("expected").join(path));
            let ok = matches!((got, want), (Ok(g), Ok(w)) if g == w);
            (
                ok,
                format!("{path}: expected byte-identical to expected/{path}"),
            )
        }
        Check::TreeUnchanged { allow } => tree_unchanged(workspace, task_dir, allow),
    };
    CheckResult { kind, ok, detail }
}

fn tree_unchanged(workspace: &Path, task_dir: &Path, allow: &[String]) -> (bool, String) {
    let fixture = task_dir.join("fixture");
    let (Ok(fix_files), Ok(ws_files)) = (collect_files(&fixture), collect_files(workspace)) else {
        return (false, "cannot read fixture or workspace tree".into());
    };
    for rel in fix_files.iter() {
        if allowed(allow, rel) {
            continue;
        }
        let (Ok(got), Ok(want)) = (
            std::fs::read(workspace.join(rel)),
            std::fs::read(fixture.join(rel)),
        ) else {
            return (false, format!("{rel}: fixture file missing in workspace"));
        };
        if got != want {
            return (
                false,
                format!("{rel}: modified (tree must stay unchanged outside {allow:?})"),
            );
        }
    }
    for rel in ws_files.iter() {
        if !fix_files.contains(rel) && !allowed(allow, rel) {
            return (
                false,
                format!("{rel}: unexpected new file outside {allow:?}"),
            );
        }
    }
    (true, "tree unchanged outside allow-list".into())
}

/// Convenience: run a whole list; `pass` is true only when every check passes.
pub fn verify_all(checks: &[Check], workspace: &Path, task_dir: &Path) -> (bool, Vec<CheckResult>) {
    let results: Vec<CheckResult> = checks
        .iter()
        .map(|c| verify(c, workspace, task_dir))
        .collect();
    let pass = results.iter().all(|r| r.ok);
    (pass, results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Build a task dir (`fixture/`, `expected/`) + a workspace copy.
    fn world(tmp: &Path) -> (PathBuf, PathBuf) {
        let task = tmp.join("task");
        let ws = tmp.join("ws");
        std::fs::create_dir_all(task.join("fixture")).unwrap();
        std::fs::create_dir_all(task.join("expected")).unwrap();
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(task.join("fixture/a.txt"), "alpha\n").unwrap();
        std::fs::write(ws.join("a.txt"), "alpha\n").unwrap();
        (task, ws)
    }

    #[test]
    fn contains_equals_and_tree_checks_pass_on_an_exact_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let (task, ws) = world(tmp.path());
        std::fs::write(task.join("expected/a.txt"), "beta\n").unwrap();
        std::fs::write(ws.join("a.txt"), "beta\n").unwrap();
        std::fs::write(ws.join("note.txt"), "done\n").unwrap();

        let checks = vec![
            Check::FileContains {
                path: "a.txt".into(),
                text: "beta".into(),
            },
            Check::FileNotContains {
                path: "a.txt".into(),
                text: "alpha".into(),
            },
            Check::FileEqualsExpected {
                path: "a.txt".into(),
            },
            Check::Exists {
                path: "note.txt".into(),
            },
            Check::NotExists {
                path: "ghost.txt".into(),
            },
            Check::TreeUnchanged {
                allow: vec!["a.txt".into(), "note.txt".into()],
            },
        ];
        let (pass, results) = verify_all(&checks, &ws, &task);
        assert!(pass, "expected all checks green: {:?}", results);
    }

    #[test]
    fn each_check_fails_on_its_own_kind_of_damage() {
        let tmp = tempfile::tempdir().unwrap();
        let (task, ws) = world(tmp.path());
        std::fs::write(task.join("expected/a.txt"), "beta\n").unwrap();
        // Workspace: a.txt untouched (so FileEqualsExpected fails), plus a
        // stray new file (TreeUnchanged fails).
        std::fs::write(ws.join("stray.txt"), "x\n").unwrap();

        let cases = vec![
            Check::FileContains {
                path: "a.txt".into(),
                text: "beta".into(),
            },
            Check::FileNotContains {
                path: "a.txt".into(),
                text: "alpha".into(),
            },
            Check::FileEqualsExpected {
                path: "a.txt".into(),
            },
            Check::Exists {
                path: "ghost.txt".into(),
            },
            Check::NotExists {
                path: "a.txt".into(),
            },
            Check::TreeUnchanged { allow: vec![] },
        ];
        for check in cases {
            let r = verify(&check, &ws, &task);
            assert!(!r.ok, "check {:?} should fail but passed", r.kind);
        }
    }

    #[test]
    fn tree_unchanged_ignores_noise_but_not_real_files() {
        let tmp = tempfile::tempdir().unwrap();
        let (task, ws) = world(tmp.path());
        std::fs::create_dir_all(ws.join("__pycache__")).unwrap();
        std::fs::write(ws.join("__pycache__/x.cpython-313.pyc"), "\0").unwrap();
        std::fs::write(ws.join(".DS_Store"), "\0").unwrap();
        // Noise alone: tree still counts as unchanged.
        let r = verify(&Check::TreeUnchanged { allow: vec![] }, &ws, &task);
        assert!(r.ok, "{}", r.detail);
        // A real new file is not noise.
        std::fs::write(ws.join("real.txt"), "x\n").unwrap();
        let r = verify(&Check::TreeUnchanged { allow: vec![] }, &ws, &task);
        assert!(!r.ok, "new file must fail the tree check");
    }

    #[test]
    fn tree_allow_entries_match_exact_paths_or_directory_prefixes() {
        let tmp = tempfile::tempdir().unwrap();
        let (task, ws) = world(tmp.path());
        std::fs::create_dir_all(ws.join("out")).unwrap();
        std::fs::write(ws.join("out/report.txt"), "x\n").unwrap();
        std::fs::write(ws.join("top.txt"), "x\n").unwrap();

        let r = verify(
            &Check::TreeUnchanged {
                allow: vec!["out/".into(), "top.txt".into()],
            },
            &ws,
            &task,
        );
        assert!(r.ok, "{}", r.detail);
        // Negative probe: `out` without the slash must not match `out/report.txt`.
        let r = verify(
            &Check::TreeUnchanged {
                allow: vec!["out".into()],
            },
            &ws,
            &task,
        );
        assert!(!r.ok, "prefix match without '/' must be exact-only");
    }
}
