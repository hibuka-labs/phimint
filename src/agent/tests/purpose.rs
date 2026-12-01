//! Purpose face at the wire (C 域 §3.1 acceptance): the classification
//! table's two columns land on the provider request exactly — the captured
//! wire definitions carry a required `purpose` on every write-class tool and
//! none on any read-class tool.

use super::support::*;
use phi_agent::llm_trait::LlmProvider;
use std::sync::{Arc, Mutex};

/// protects: the acceptance count — 写类全注入、读类零注入 — measured over
/// the definitions a provider actually receives, not over the policy in
/// isolation. fails_when: the wiring drops the policy somewhere between the
/// table and the wire (a column silently leaking into the other). why_new=the
/// mechanism is new. seam=display_class -> builder -> wire request;
/// no_claim=that models fill purpose well (evals owns that).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn write_class_injects_and_read_class_never_does() {
    let tmp = tempfile::tempdir().unwrap();
    let provider = Arc::new(CapturingMockProvider {
        system_prompts: Mutex::new(Vec::new()),
        tools: Mutex::new(Vec::new()),
    });
    let (approval, policy, _approval_rx, _mode) =
        crate::approval::build_live_approval("auto", None);
    let (agent, _resolver, _telemetry, _bg_registry, _canvas_activity) =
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
            None,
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

    let mut injected = Vec::new();
    let mut untouched = Vec::new();
    for def in &tools {
        let name = def["function"]["name"].as_str().unwrap();
        let parameters = &def["function"]["parameters"];
        let purpose = parameters.get("properties").and_then(|p| p.get("purpose"));
        if purpose.is_some() {
            injected.push(name.to_string());
            assert_eq!(
                purpose,
                Some(&serde_json::json!({ "type": "string" })),
                "{name}: the injected body must stay the bare type marker"
            );
            assert!(
                parameters["required"]
                    .as_array()
                    .is_some_and(|req| req.iter().any(|v| v.as_str() == Some("purpose"))),
                "{name}: purpose must ride required, got {parameters}"
            );
        } else {
            untouched.push(name.to_string());
        }
        // Every captured tool agrees with the table verdict, listed or
        // unlisted (the fail-safe default).
        assert_eq!(
            purpose.is_some(),
            verdicts.requires_purpose(name),
            "verdict mismatch on {name}"
        );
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

    // 清单计数断言: write-class fully injected, read-class zero.
    assert!(
        !required_on_wire.is_empty(),
        "no write-class tool on the wire?"
    );
    assert!(
        !optional_on_wire.is_empty(),
        "no read-class tool on the wire?"
    );
    for name in &required_on_wire {
        assert!(
            injected.iter().any(|n| n == *name),
            "write-class {name} must be injected ({injected:?})"
        );
    }
    for name in &optional_on_wire {
        assert!(
            untouched.iter().any(|n| n == *name),
            "read-class {name} must carry zero injection ({untouched:?})"
        );
    }
    // Count form: exactly one injection per required verdict on the wire.
    let expected: usize = tools
        .iter()
        .filter(|d| verdicts.requires_purpose(d["function"]["name"].as_str().unwrap()))
        .count();
    assert_eq!(
        injected.len(),
        expected,
        "one injection per required verdict, no more"
    );
}
