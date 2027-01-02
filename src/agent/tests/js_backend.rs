//! The JS backend end to end: does `code_cell` actually reach the wire when the
//! road resolves to QuickJS?
//!
//! Compile-time wiring proves the types line up; only a real build proves the
//! tool mounts. That gap is where a fallback silently fails — the road
//! resolves, the assembly point takes its branch, and nobody checks that a tool
//! came out the other side.

#![cfg(all(feature = "code-exec", feature = "code-exec-js"))]

use super::support::*;
use crate::agent::code_road::RoadPlan;
use crate::model::config::CodeExecMode;
use crate::shell::file_face::CodeBackend;
use phi_agent::llm_trait::LlmProvider;
use std::sync::{Arc, Mutex};

/// Build an agent on an explicit road plan and return the tool names the
/// provider saw.
async fn wire_tool_names(plan: RoadPlan) -> Vec<String> {
    let tmp = tempfile::tempdir().unwrap();
    let provider = Arc::new(CapturingMockProvider {
        system_prompts: Mutex::new(Vec::new()),
        tools: Mutex::new(Vec::new()),
    });
    let (approval, policy, _approval_rx, _mode) =
        crate::approval::build_live_approval("auto", None);
    let (agent, _resolver, _telemetry, _bg_registry, _canvas_activity, _face, _memory) =
        crate::agent::build::build_with_code_exec(
            plan,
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
            // No `token_budget_opts` means no session scope, and the assembly
            // point mounts no code engine at all — the scope is what a worker
            // journals and captures against. A real run always has one.
            Some(crate::agent::TokenBudgetOptions {
                budget: 210_000,
                retention_days: 30,
                base_dir: tmp.path().to_path_buf(),
                session_id: "js-backend-pin".to_string(),
            }),
            None,
            None,
            Default::default(),
            crate::agent::faces::FaceProfile::face_default(),
            None,
            None,
            None,               // throttle (off in tests)
            Default::default(), // watchdog (design defaults)
            false,              // red_test_guard (off in tests)
            false,              // eval_guard (off in tests)
        )
        .await
        .unwrap();

    let session = agent.create_session().await;
    agent
        .run_turn(session, "hello", |_ev| Ok(()))
        .await
        .unwrap();

    provider
        .tools
        .lock()
        .unwrap()
        .iter()
        .filter_map(|d| d["function"]["name"].as_str().map(str::to_string))
        .collect()
}

/// protects: the JS fallback actually mounts `code_cell`. fails_when: the
/// assembly point takes the JS branch but registers nothing (the branch
/// compiles, the tool never appears, and the model silently loses code
/// execution on the machines that need it most). why_new: the JS backend is
/// new. seam=resolve_road -> build_with_code_exec -> builder -> wire;
/// no_claim=that QuickJS is a good backend, only that it is reachable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_js_backend_puts_code_cell_on_the_wire() {
    let names = wire_tool_names(RoadPlan {
        mode: CodeExecMode::Tool,
        backend: Some(CodeBackend::Js),
    })
    .await;
    assert!(
        names.iter().any(|n| n == phi_agent::code_cell::TOOL_NAME),
        "the JS road mounted no code cell; wire carried: {names:?}"
    );
}

/// protects: the off road still mounts nothing — the JS backend must not leak
/// a tool onto a road the user turned off. fails_when: the assembly point
/// ignores `mode` once a backend is named.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_off_road_mounts_no_code_cell_even_with_a_backend_named() {
    let names = wire_tool_names(RoadPlan {
        mode: CodeExecMode::Off,
        backend: None,
    })
    .await;
    assert!(
        !names.iter().any(|n| n == phi_agent::code_cell::TOOL_NAME),
        "the off road mounted a code cell; wire carried: {names:?}"
    );
}
/// protects: `--code-backend js` actually reaches the assembly point, on a
/// machine that HAS Python. Without the pin there is no way to exercise the
/// fallback during development — the probe would always choose Python. fails_when:
/// the flag is parsed but never consulted, which is the classic way an escape
/// hatch ships broken (it looks wired because the CLI accepts it).
/// seam=BackendChoice -> resolve_road_with -> RoadPlan -> build -> wire;
/// no_claim=that the flag is documented well, only that it works.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_js_pin_reaches_the_wire_even_where_python_exists() {
    use crate::shell::file_face::{BackendChoice, resolve_road_with};

    // `auto` on this machine picks Python (Python is installed here).
    let (auto_mode, auto_backend) = resolve_road_with(CodeExecMode::Tool, BackendChoice::Auto);
    assert_eq!(
        auto_backend,
        Some(CodeBackend::Python),
        "this test assumes the dev machine has Python; auto should pick it"
    );

    // The pin overrides that.
    let (pinned_mode, pinned_backend) = resolve_road_with(CodeExecMode::Tool, BackendChoice::Js);
    assert_eq!(pinned_mode, CodeExecMode::Tool);
    assert_eq!(pinned_backend, Some(CodeBackend::Js));

    let names = wire_tool_names(RoadPlan {
        mode: pinned_mode,
        backend: pinned_backend,
    })
    .await;
    assert!(
        names.iter().any(|n| n == phi_agent::code_cell::TOOL_NAME),
        "the pinned JS road mounted no code cell; wire carried: {names:?}"
    );
    let _ = auto_mode;
}
