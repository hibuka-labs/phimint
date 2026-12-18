//! Guards for the batch-face finishing protocol (the `# Finishing` section):
//! face-lite carries it, the shipped interactive face renders byte-identical
//! without it, and the protocol text stays task-agnostic (no benchmark
//! vocabulary — a product prompt, not a SWE prompt).

use super::super::prompt::*;
use crate::agent::faces::FaceProfile;

fn compose(face: &FaceProfile) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let resolver =
        crate::shell::skills::SkillResolver::from_dirs(&[tmp.path().join("nonexistent")]);
    compose_system_prompt(&resolver, face)
}

/// Value: protects=the finishing protocol reaches the batch face (the SWE
/// 350 regression/partial cluster: 13 tasks that fixed the target and broke
/// or missed the rest). fails_when=face-lite renders without `# Finishing`.
/// why_new=the batch-face finishing protocol is new.
#[test]
fn face_lite_carries_the_finishing_protocol() {
    let prompt = compose(&FaceProfile::face_lite());
    assert!(prompt.contains("# Finishing"), "{prompt}");
    assert!(
        prompt.contains("regresses tests that passed before"),
        "{prompt}"
    );
    assert!(prompt.contains("every point it names"), "{prompt}");
    assert!(prompt.contains("source-only"), "{prompt}");
}

/// Value: protects=the order and the bound — the section must say land the
/// change first and narrow the scope rather than re-run a suite that will
/// not finish. An unbounded "widen to the full suite" wording cost one
/// benchmark task its whole budget: 147 turns, no change written. fails_when=
/// either half of the guardrail is dropped. why_new=the guardrail is new.
#[test]
fn the_finishing_protocol_bounds_its_own_verification() {
    let prompt = compose(&FaceProfile::face_lite());
    assert!(
        prompt.contains("Land the change first, then verify it"),
        "the change must land before verification eats the budget: {prompt}"
    );
    assert!(
        prompt.contains("means narrow the scope, not run it again"),
        "a suite that will not finish must be narrowed, not retried: {prompt}"
    );
    assert!(
        prompt.contains("not add throwaway test files"),
        "probing with new test files is how a run spends its budget: {prompt}"
    );
    assert!(
        prompt.contains("instead of running out the clock"),
        "an unfinished verification is reported, not retried forever: {prompt}"
    );
}

/// Value: protects=the interactive face stays byte-identical — the finishing
/// protocol is a batch-only section (Codex splits the same way on its
/// approval mode). fails_when=face-default picks the section up.
/// why_new=the section is new; no_claim=that interactive users never run
/// tests (they do, prompted by the user in the loop).
#[test]
fn the_shipped_face_stays_without_the_finishing_protocol() {
    let prompt = compose(&FaceProfile::face_default());
    assert!(!prompt.contains("# Finishing"), "{prompt}");
    assert!(
        !FaceProfile::face_default().behavior().finishing,
        "face-default declares nothing"
    );
}

/// Value: protects=profile honesty — face-lite opts in through the declared
/// `behavior.finishing` key and the loader rejects a non-boolean value.
/// fails_when=the key is dropped or coerced silently.
#[test]
fn finishing_is_a_declared_behavior_switch() {
    assert!(
        FaceProfile::face_lite().behavior().finishing,
        "face-lite is the batch face"
    );
    let bad = FaceProfile::from_value(
        "t",
        &serde_json::json!({
            "name": "t",
            "tools": {"resident": ["read_file"], "deferred": [], "triggered": []},
            "behavior": {"finishing": "yes"}
        }),
    );
    assert!(bad.is_err(), "a non-boolean finishing must fail startup");
}

/// Value: protects=root-fix methodology at product altitude — the bucket-B
/// misses these were made of: one call site fixed out of seven (no sibling
/// sweep), the symptom patched where the value is converted (no trace-back),
/// the contract unread. Worded as principles like the comparable agent
/// prompt, not as tool choreography. fails_when=the section drops any of the
/// three. why_new=the paragraph is new (drawn from the 2026-12 hermes
/// comparison).
#[test]
fn the_finishing_protocol_names_the_root_fix_principles() {
    let prompt = compose(&FaceProfile::face_lite());
    // Whitespace-flattened: the const wraps lines; pins must survive rewrap.
    let flat = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("check sibling call paths"),
        "the class of the flaw is fixed, not the one site: {prompt}"
    );
    assert!(
        flat.contains("fix the class, not just the reported site"),
        "the sweep names its goal: {prompt}"
    );
    assert!(
        flat.contains("Trace a wrong value back to where it is produced or converted"),
        "a wrong value is fixed at its source: {prompt}"
    );
    assert!(
        flat.contains("The tests' assertions are the contract"),
        "the contract comes before the edit: {prompt}"
    );
}

/// Value: protects=the write-it bound — a run that explored for 99 turns and
/// wrote no file change burned its whole budget and produced nothing; past
/// the point of knowing, more exploration wastes the run. fails_when=the
/// bound sentence is dropped. why_new=the bound is new.
#[test]
fn the_finishing_protocol_stops_exploration_at_the_write_point() {
    let prompt = compose(&FaceProfile::face_lite());
    let flat = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("When you know enough to write the change, write it"),
        "exploration must end in a change: {prompt}"
    );
    assert!(
        flat.contains("exploring past that point only spends the budget"),
        "the bound names its reason: {prompt}"
    );
}

/// Value: protects=task-agnostic wording — the protocol is a product prompt
/// for any unattended batch face, not a SWE harness patch in disguise.
/// fails_when=a benchmark word leaks into the section.
#[test]
fn the_finishing_protocol_carries_no_benchmark_vocabulary() {
    for word in ["SWE", "bench", "patch", "testbed", "issue_description"] {
        assert!(
            !FINISHING_PROMPT.contains(word),
            "benchmark vocabulary in the product prompt: {word}"
        );
    }
}
