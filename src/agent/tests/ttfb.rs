//! Product wiring pin for the LLM first-byte watchdog knob
//! (`agent.llm_ttfb_timeout_secs` in config.json).

use phi_agent::llm_trait::LlmProvider;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::support::CapturingMockProvider;

/// protects: the resolved `agent.llm_ttfb_timeout_secs` reaches the engine
/// that serves the calls — session swe-mimo-6690 is the cost of the gap:
/// the knob existed nowhere and a 60 s watchdog killed a healthy slow-prefill
/// call at the 24th turn of a 13-minute run. fails_when: the value is parsed
/// and dropped on the floor before the builder, so a deployment raising it
/// still gets the shipped default. no_claim: the timeout mechanics —
/// agent-base's llm_engine tests own the watchdog itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_ttfb_knob_reaches_the_engine() {
    let workspace = tempfile::tempdir().unwrap();
    let provider = Arc::new(CapturingMockProvider {
        system_prompts: Mutex::new(Vec::new()),
        tools: Mutex::new(Vec::new()),
    });
    let (approval, policy, _approval_rx, _mode) =
        crate::approval::build_live_approval("auto", None);
    let (agent, _resolver, _telemetry, _bg_registry, _canvas_activity, _face, _memory) =
        crate::agent::build::build(
            provider.clone() as Arc<dyn LlmProvider>,
            approval,
            policy,
            1_000,
            workspace.path().to_path_buf(),
            1024,
            "low",
            "mock-model".to_string(),
            vec![],
            None,
            None,
            None,
            Default::default(),
            crate::agent::faces::FaceProfile::face_default(),
            Some(Duration::from_secs(3)), // ttfb_timeout under test
            None,                         // throttle (off in tests)
            Default::default(),           // watchdog (design defaults)
            false,                        // red_test_guard (off in tests)
            false,                        // eval_guard (off in tests)
        )
        .await
        .unwrap();
    assert_eq!(
        agent.runtime().llm_engine().ttfb_timeout(),
        Duration::from_secs(3),
        "the product knob must reach the engine's watchdog"
    );
}

/// protects: an absent `agent.llm_ttfb_timeout_secs` leaves the engine's
/// shipped default (600 s) in force — the number the docs promise. fails_when:
/// a default drifts on one side and the docs lie on the other; this test is
/// the two-sided pin (agent-base's llm_engine tests pin the same number).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_absent_knob_keeps_the_shipped_default() {
    let workspace = tempfile::tempdir().unwrap();
    let provider = Arc::new(CapturingMockProvider {
        system_prompts: Mutex::new(Vec::new()),
        tools: Mutex::new(Vec::new()),
    });
    let (approval, policy, _approval_rx, _mode) =
        crate::approval::build_live_approval("auto", None);
    let (agent, _resolver, _telemetry, _bg_registry, _canvas_activity, _face, _memory) =
        crate::agent::build::build(
            provider.clone() as Arc<dyn LlmProvider>,
            approval,
            policy,
            1_000,
            workspace.path().to_path_buf(),
            1024,
            "low",
            "mock-model".to_string(),
            vec![],
            None,
            None,
            None,
            Default::default(),
            crate::agent::faces::FaceProfile::face_default(),
            None,               // ttfb_timeout: absent
            None,               // throttle (off in tests)
            Default::default(), // watchdog (design defaults)
            false,              // red_test_guard (off in tests)
            false,              // eval_guard (off in tests)
        )
        .await
        .unwrap();
    assert_eq!(
        agent.runtime().llm_engine().ttfb_timeout(),
        Duration::from_secs(600),
        "absent knob: the shipped default rules"
    );
}
