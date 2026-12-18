//! Guards for the batch-face finishing protocol (the `# Finishing` section):
//! face-lite carries it, the shipped interactive face renders byte-identical
//! without it, and the protocol stays an action script (no benchmark
//! vocabulary — a product prompt, not a benchmark prompt).

use super::super::prompt::*;
use crate::agent::faces::FaceProfile;

fn compose(face: &FaceProfile) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let resolver =
        crate::shell::skills::SkillResolver::from_dirs(&[tmp.path().join("nonexistent")]);
    compose_system_prompt(&resolver, face)
}

/// Whitespace-flattened view: the const wraps lines; pins must survive rewrap.
fn flat(prompt: &str) -> String {
    prompt.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Value: protects=the finishing protocol reaching the batch face — the SWE
/// 350 regression cluster (13 tasks that fixed the target and broke or missed
/// the rest) is what it exists for. fails_when=face-lite renders without
/// `# Finishing`. why_new=the batch-face finishing protocol is new.
#[test]
fn face_lite_carries_the_finishing_protocol() {
    let prompt = compose(&FaceProfile::face_lite());
    assert!(prompt.contains("# Finishing"), "{prompt}");
}

/// Value: protects=the precedent-first opening — the golden-target autopsy
/// (ruff-15309: 90 turns designing a fix from scratch, hermes 32 turns
/// copying the codebase's own sibling fixes) showed the fix must take its
/// shape from a precedent in the repo, and the contract is read before the
/// edit. fails_when=the precedent step or the contract step is dropped.
/// why_new=the 2026-12-18 rewrite turned the acceptance checklist into an
/// action script.
#[test]
fn the_finishing_protocol_seeks_a_precedent_first() {
    let prompt = compose(&FaceProfile::face_lite());
    let flat = flat(&prompt);
    assert!(
        flat.contains("find how this codebase fixes things like this"),
        "the fix's shape comes from the repo: {prompt}"
    );
    assert!(
        flat.contains("then fix it the same way"),
        "the precedent is followed, not reinvented: {prompt}"
    );
    assert!(
        flat.contains("read the failing tests' assertions"),
        "the contract is read before the edit: {prompt}"
    );
}

/// Value: protects=the converge loop — land the smallest change and let the
/// tests judge it; pass means done. The prior checklist wording inflated
/// thinking fourfold (1,777 vs 430 tokens per turn) without adding wins:
/// acceptance criteria invite deliberation, actions invite progress.
/// fails_when=the loop or the done condition is dropped.
#[test]
fn the_finishing_protocol_lands_small_and_stops_on_green() {
    let prompt = compose(&FaceProfile::face_lite());
    let flat = flat(&prompt);
    assert!(
        flat.contains("Apply the smallest change that could work"),
        "a hypothesis lands as a change, not as more thinking: {prompt}"
    );
    assert!(
        flat.contains("run the relevant tests"),
        "the tests are the judge: {prompt}"
    );
    assert!(
        flat.contains("if they pass, the work is done"),
        "passing tests close the task, not a self-audit: {prompt}"
    );
    assert!(
        flat.contains("If they fail, fix and re-run"),
        "failing tests loop back into the fix: {prompt}"
    );
    assert!(
        flat.contains("Keep the diff to source files"),
        "the diff stays source-only: {prompt}"
    );
    assert!(
        flat.contains("Report what changed and what passed"),
        "the report is grounded in what ran: {prompt}"
    );
}

/// Value: protects=the anti-deliberation policy — the long-run autopsy
/// (2026-12-18) showed the burn path is "uncertain fact resolved by thinking"
/// (one 3k-token deliberation per fact) while the comparison agent probes
/// (one 30-token command per fact). This sentence routes facts to tools.
/// fails_when=the policy is dropped. why_new=the policy is new.
#[test]
fn the_finishing_policy_routes_facts_to_tools() {
    let prompt = compose(&FaceProfile::face_lite());
    let flat = flat(&prompt);
    assert!(
        flat.contains("Use tools, not mental computation"),
        "facts belong to probes: {prompt}"
    );
    assert!(
        flat.contains("probe instead"),
        "uncertainty resolves by probing: {prompt}"
    );
    assert!(
        flat.contains("retry with a broader query before concluding"),
        "an empty tool result is not an answer: {prompt}"
    );
}

/// Value: protects=the interactive face staying byte-identical — the
/// finishing protocol is a batch-only section (Codex splits the same way on
/// its approval mode). fails_when=face-default picks the section up.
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

/// Value: protects=task-agnostic wording — the protocol is a product prompt
/// for any unattended batch face, not a benchmark harness patch in disguise.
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
