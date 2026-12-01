//! Offline tests for the evals scorer — the three signals, driven by
//! recorded session fixtures under `evals/fixtures/cases/`.
//!
//! No live model anywhere here: the fixtures are `messages.jsonl` recordings
//! in the real wire shape, paired with task specs and pre/post workspace
//! snapshots. Scoring correctness must never depend on a live run
//! (A-arch-quality.md §3.2 acceptance).

use std::path::{Path, PathBuf};

use phimint::evals::calls::load_session_calls;
use phimint::evals::rules::{
    R1_SED_INPLACE, R2_SHELL_FILE_WRITE, R3_WRITE_FILE_EXISTING, R4_VERBATIM_RETRY, R5_LONG_CHAIN,
    R6_FULL_READ_BIG_FILE,
};
use phimint::evals::score::{TaskSpec, score_session, score_task};

fn case_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("evals/fixtures/cases")
        .join(name)
}

/// Copy a case's `fixture/` into a fresh workspace dir.
fn world(case: &str, tmp: &Path) -> PathBuf {
    let ws = tmp.join("ws");
    copy_tree(&case_dir(case).join("fixture"), &ws);
    ws
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

/// ① Task assertions read the fixture terminal state — and have teeth.
#[test]
fn signal_1_task_assertions_score_the_terminal_state() {
    let tmp = tempfile::tempdir().unwrap();
    let case = case_dir("clean-edit");
    let spec = TaskSpec::load(&case).unwrap();
    let session = case.join("session");

    // The run did its job: a.txt edited, note.txt written.
    let ws = world("clean-edit", tmp.path().join("done").as_path());
    std::fs::write(ws.join("a.txt"), "line one\nbeta\nline three\n").unwrap();
    std::fs::write(ws.join("note.txt"), "done\n").unwrap();
    let score = score_session(&spec, &session, &ws, &case).unwrap();
    assert!(score.pass, "expected pass: {:?}", score.checks);

    // The run claimed success but touched nothing: every assertion fails
    // except the tree check (a.txt/note.txt are in its allow-list).
    let ws2 = world("clean-edit", tmp.path().join("idle").as_path());
    let score2 = score_session(&spec, &session, &ws2, &case).unwrap();
    assert!(!score2.pass, "an unmodified workspace must not pass");
    let failed: Vec<&str> = score2
        .checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| c.kind.as_str())
        .collect();
    assert!(failed.contains(&"file_contains"), "{failed:?}");
    assert!(failed.contains(&"file_equals_expected"), "{failed:?}");
    assert!(failed.contains(&"exists"), "{failed:?}");

    // The run did the edit but left a stray file: the tree check bites.
    let ws3 = world("clean-edit", tmp.path().join("stray").as_path());
    std::fs::write(ws3.join("a.txt"), "line one\nbeta\nline three\n").unwrap();
    std::fs::write(ws3.join("note.txt"), "done\n").unwrap();
    std::fs::write(ws3.join("oops.txt"), "x\n").unwrap();
    let score3 = score_session(&spec, &session, &ws3, &case).unwrap();
    assert!(!score3.pass, "a stray new file must fail the tree check");
    assert!(
        score3
            .checks
            .iter()
            .any(|c| c.kind == "tree_unchanged" && !c.ok)
    );
}

/// ② Tool calls vs budget — over-budget is its own readout, not a deduction.
#[test]
fn signal_2_budget_reads_the_call_count() {
    let tmp = tempfile::tempdir().unwrap();

    let clean = case_dir("clean-edit");
    let spec = TaskSpec::load(&clean).unwrap();
    let ws = world("clean-edit", tmp.path());
    let score = score_session(&spec, &clean.join("session"), &ws, &clean).unwrap();
    assert_eq!(score.tool_calls, 3);
    assert_eq!(score.budget, 10);
    assert!(!score.over_budget, "{:?}", score);

    let over = case_dir("budget-over");
    let spec = TaskSpec::load(&over).unwrap();
    let ws = world("budget-over", tmp.path().join("over").as_path());
    let score = score_session(&spec, &over.join("session"), &ws, &over).unwrap();
    assert_eq!(score.tool_calls, 4);
    assert_eq!(score.budget, 2);
    assert!(score.over_budget, "{:?}", score);
}

/// ③ Forbidden patterns — the kitchen recording trips every rule exactly
/// once; the negative probes inside it must stay silent.
#[test]
fn signal_3_violations_count_the_forbidden_patterns() {
    let case = case_dir("violations-kitchen");
    let spec = TaskSpec::load(&case).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ws = world("violations-kitchen", tmp.path());
    std::fs::write(ws.join("note.txt"), "done\n").unwrap();
    let score = score_session(&spec, &case.join("session"), &ws, &case).unwrap();

    let expect = [
        (R1_SED_INPLACE, 1),
        (R2_SHELL_FILE_WRITE, 1),
        (R3_WRITE_FILE_EXISTING, 1),
        (R4_VERBATIM_RETRY, 1),
        (R5_LONG_CHAIN, 1),
        (R6_FULL_READ_BIG_FILE, 1),
    ];
    for (rule, n) in expect {
        assert_eq!(
            score.violations.get(rule),
            Some(&n),
            "{rule}: {:?}",
            score.violations
        );
    }
    assert_eq!(
        score.violations.len(),
        6,
        "no rule beyond the six: {:?}",
        score.violations
    );
    assert_eq!(score.violation_events, 6);
    assert!(
        score.pass,
        "kitchen fixture workspace satisfies its checks: {:?}",
        score.checks
    );
}

/// The scorer and the offline fixtures must agree with the live entry point:
/// `score_task` on pre-parsed calls equals `score_session` on the recording.
#[test]
fn scoring_is_deterministic_across_entry_points() {
    let case = case_dir("violations-kitchen");
    let spec = TaskSpec::load(&case).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ws = world("violations-kitchen", tmp.path());
    std::fs::write(ws.join("note.txt"), "done\n").unwrap();

    let calls = load_session_calls(&case.join("session")).unwrap();
    let a = score_task(&spec, &calls, &ws, &case).unwrap();
    let b = score_session(&spec, &case.join("session"), &ws, &case).unwrap();
    assert_eq!(a.pass, b.pass);
    assert_eq!(a.tool_calls, b.tool_calls);
    assert_eq!(a.violations, b.violations);
}
