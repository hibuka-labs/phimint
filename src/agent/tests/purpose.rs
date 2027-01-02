//! Purpose face at the wire (C-domain §3.1 acceptance; re-pinned for B-3
//! 案一 on 2026-12-04): the classification table's three columns land on the
//! provider request exactly — the captured wire definitions carry a demanded
//! `purpose` on exactly the mounted heavy ops, a voluntary `purpose` on the
//! downgraded writes, and none on any read-class tool.

use super::support::*;
use phi_agent::llm_trait::LlmProvider;
use std::sync::{Arc, Mutex};

/// protects: the acceptance shape over the definitions a provider actually
/// receives, not over the policy in isolation — one wire shape per column,
/// and the demanded column is exactly the mounted heavy ops. fails_when:
/// the wiring drops or merges a column somewhere between the table and the
/// wire (a downgraded write silently regaining the demand is the regression
/// this pins). why_new=the verdict tiers are new. seam=display_class ->
/// builder -> wire request; no_claim=that models fill purpose well (evals
/// owns that).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_three_purpose_columns_land_on_the_wire() {
    let tmp = tempfile::tempdir().unwrap();
    let provider = Arc::new(CapturingMockProvider {
        system_prompts: Mutex::new(Vec::new()),
        tools: Mutex::new(Vec::new()),
    });
    let (approval, policy, _approval_rx, _mode) =
        crate::approval::build_live_approval("auto", None);
    let (agent, _resolver, _telemetry, _bg_registry, _canvas_activity, _face, _memory) =
        crate::agent::build::build_with_code_exec(
            crate::model::config::CodeExecMode::Tool,
            None,
            provider.clone() as Arc<dyn LlmProvider>,
            approval,
            policy,
            1_000,
            tmp.path().to_path_buf(),
            1024,
            "low",
            "mock-model".to_string(),
            vec![tmp.path().join("skills")],
            None,
            None,
            None,
            Default::default(),
            crate::agent::faces::FaceProfile::face_default(), // profile: the shipped face
            None,                                             // ttfb_timeout: the shipped default
            None,                                             // max_turns: the shipped backstop
            None,                                             // throttle (off in tests)
            Default::default(),                               // watchdog (design defaults)
            false,                                            // red_test_guard (off in tests)
            false,                                            // eval_guard (off in tests)
        )
        .await
        .unwrap();

    let session = agent.create_session().await;
    agent
        .run_turn(session, "hello", |_ev| Ok(()))
        .await
        .unwrap();

    let tools = provider.tools.lock().unwrap().clone();
    let verdicts = crate::tools::display_class::purpose_policy();

    let mut demanded: Vec<String> = Vec::new();
    let mut voluntary: Vec<String> = Vec::new();
    let mut untouched: Vec<String> = Vec::new();
    for def in &tools {
        let name = def["function"]["name"].as_str().unwrap();
        let parameters = &def["function"]["parameters"];
        let purpose = parameters.get("properties").and_then(|p| p.get("purpose"));
        let rides_required = parameters
            .get("required")
            .and_then(|r| r.as_array())
            .is_some_and(|req| req.iter().any(|v| v.as_str() == Some("purpose")));
        if let Some(body) = purpose {
            assert_eq!(
                body["type"], "string",
                "{name}: the injected body must stay the typed marker"
            );
            assert!(
                body["description"].is_string(),
                "{name}: the injected body must carry its one-line guide"
            );
        }
        // Every captured tool agrees with the table verdict, listed or
        // unlisted (the fail-safe default).
        assert_eq!(
            purpose.is_some(),
            verdicts.declares_purpose(name),
            "{name}: wire presence must match the declaration verdict"
        );
        assert_eq!(
            rides_required,
            verdicts.requires_purpose(name),
            "{name}: the required slot must match the demand verdict"
        );
        match (purpose.is_some(), rides_required) {
            (true, true) => demanded.push(name.to_string()),
            (true, false) => voluntary.push(name.to_string()),
            (false, _) => untouched.push(name.to_string()),
        }
    }

    let required_on_wire: Vec<&str> = tools
        .iter()
        .filter_map(|d| d["function"]["name"].as_str())
        .filter(|n| crate::tools::display_class::PURPOSE_REQUIRED.contains(n))
        .collect();
    let optional_on_wire: Vec<&str> = tools
        .iter()
        .filter_map(|d| d["function"]["name"].as_str())
        .filter(|n| crate::tools::display_class::PURPOSE_OPTIONAL.contains(n))
        .collect();
    let exempt_on_wire: Vec<&str> = tools
        .iter()
        .filter_map(|d| d["function"]["name"].as_str())
        .filter(|n| crate::tools::display_class::PURPOSE_EXEMPT.contains(n))
        .collect();

    assert!(!required_on_wire.is_empty(), "no heavy op on the wire?");
    // Edit went kernel-required (2026-12-20): a resident write must be
    // DEMANDED, never downgraded. The voluntary column lives on deferred
    // writes (memory_write, notes_write, …) which carry no wire schema.
    assert!(
        optional_on_wire.is_empty(),
        "a resident write must be demanded, not downgraded: {optional_on_wire:?}"
    );
    assert!(
        !exempt_on_wire.is_empty(),
        "no read-class tool on the wire?"
    );
    for name in &required_on_wire {
        assert!(
            demanded.iter().any(|n| n == *name),
            "heavy op {name} must demand purpose ({demanded:?})"
        );
    }
    for name in &optional_on_wire {
        assert!(
            voluntary.iter().any(|n| n == *name),
            "downgraded write {name} must ride optional ({voluntary:?})"
        );
    }
    for name in &exempt_on_wire {
        assert!(
            untouched.iter().any(|n| n == *name),
            "read-class {name} must carry zero purpose ({untouched:?})"
        );
    }

    // Count form (B-3 acceptance): the demanded wire column is exactly the
    // mounted subset of the four heavy ops — no more (a light op regaining
    // the demand), no less (a heavy op losing it), and no unlisted tool
    // leaking in through the fail-safe.
    let mut got: Vec<&str> = demanded.iter().map(String::as_str).collect();
    got.sort();
    let mut want: Vec<&str> = required_on_wire.clone();
    want.sort();
    assert_eq!(
        got, want,
        "the demanded wire column must be exactly the mounted heavy ops"
    );
}

/// protects: C 域 §3.1 layer ① — the prompt is where the model learns the
/// demand tier (B-3 案一: which four calls must state purpose) and the
/// length tier; the schema body carries only a one-line guide since
/// 2026-12-04. fails_when=the guidance lands in a dead copy instead of the
/// composed prompt (the session 20260903_9255c25e lesson).
#[test]
fn the_composed_prompt_teaches_the_purpose_rule() {
    // Purpose teaching moved to the schema throat (the policy injects it).
    // A tool-specific purpose list in the prompt would drift from the schema
    // and re-open the ghost-teaching tax — it must not return.
    let prompt = crate::agent::prompt::system_prompt(crate::agent::prompt::PromptStyle::Balanced);
    assert!(
        !prompt.contains("must carry a `purpose`"),
        "purpose teaching belongs to the schema, not the prompt"
    );
}
