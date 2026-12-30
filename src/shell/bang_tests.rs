//! Tests for [`super`] — the `!cmd` local-exec lane (split out like
//! `local_shell_tests.rs`; `#[path]` keeps private-item access).

use super::*;

fn both_halves(flow: ShellFlow) -> (String, String) {
    match flow {
        ShellFlow::AnswerAndRecord { display, record } => (display, record),
        other => panic!("expected AnswerAndRecord, got a settle-only flow: {other:?}"),
    }
}

/// protects: `!cmd` runs locally and composes both halves — display is the
/// human's copy (raw output), record is `$ cmd` + output for the model's
/// history, and neither half is model-formatted vocabulary.
/// fails_when: either half is missing, or the record loses the command line.
/// no_claim: exact spacing inside the output body.
#[tokio::test]
async fn bang_runs_the_command_and_composes_both_halves() {
    let (display, record) = both_halves(run_bang("!echo hi").await);
    assert!(display.contains("hi"), "{display}");
    assert!(record.starts_with("$ echo hi"), "{record}");
    assert!(record.contains("hi"), "{record}");
}

/// protects: a failing command names its exit code in both halves — the user
/// and the model both learn the command did not succeed.
/// fails_when: a non-zero exit looks like success. no_claim: the failure
/// sentence around the code.
#[tokio::test]
async fn bang_names_a_nonzero_exit() {
    let (display, record) = both_halves(run_bang("!echo oops >&2; exit 2").await);
    assert!(
        display.contains("oops") && display.contains("2"),
        "{display}"
    );
    assert!(record.contains("oops") && record.contains("2"), "{record}");
}

/// protects: an empty `!` runs nothing and records nothing — it settles as a
/// note (an `Answer`, no history write). fails_when: a bare `!` lands in the
/// model's history or spawns a shell. no_claim: the note's wording.
#[tokio::test]
async fn bang_with_no_command_is_a_note_not_a_record() {
    match run_bang("!").await {
        ShellFlow::Answer(_) => {}
        _ => panic!("an empty command must not reach history"),
    }
}

/// protects: history stays bounded — a runaway output is capped in the
/// record with a truncation marker, and the display cap is the looser of the
/// two. fails_when: an unbounded record poisons the context window, or the
/// cap silently loses the tail. no_claim: the marker's wording.
#[tokio::test]
async fn bang_caps_the_record_and_the_display() {
    let flow = run_bang("!i=0; while [ $i -lt 8000 ]; do echo line-$i; i=$((i+1)); done").await;
    let (display, record) = both_halves(flow);
    assert!(
        record.len() <= RECORD_CAP * 4,
        "record is capped: {} bytes",
        record.len()
    );
    assert!(record.contains("truncated"), "{record}");
    assert!(
        display.len() <= DISPLAY_CAP * 4,
        "display is capped: {} bytes",
        display.len()
    );
}

/// protects: a timed-out command says so instead of hanging the lane — the
/// user sees the timeout, the record carries it too.
/// fails_when: the lane blocks past the fuse or the timeout is silent.
/// no_claim: the timeout wording.
#[tokio::test]
async fn bang_says_timed_out() {
    let (display, record) = both_halves(run_bang_at("!sleep 30", 100).await);
    assert!(display.contains("timed out"), "{display}");
    assert!(record.contains("timed out"), "{record}");
}
