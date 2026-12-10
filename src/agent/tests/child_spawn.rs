//! Sub-agent spawn e2e — the 2026-12-10 incident (session 20261210_3244686c:
//! 40 spawns, every one "Failed to spawn agent: Tool 'ask_user' not
//! registered"). The child kit's promise (the per-kind face carved from
//! `CHILD_ROSTER`) and the delivery seam (`business_tools` — the build-time
//! builder registrations children inherit) must match, or spawn dies in the
//! whitelist validation ("resolves nowhere → ToolNotFound"). The 12-05
//! explicit roster grew promises the seam cannot keep; this pins the two
//! back together.

use super::super::*;
use super::support::*;
use phi_agent::llm_trait::LlmProvider;
use serde_json::json;
use std::sync::{Arc, Mutex};

/// Build the production-shaped agent and spawn one child per face kind —
/// the default (read-only) face and the write face both. The spawn tool
/// lands post-build (`setup_multi_agent`), the same registry the model
/// calls from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spawn_delivers_the_face_it_promises() {
    let _guard = crate::shell::context_rotation::global_compactor_test_lock()
        .lock()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let provider = Arc::new(CapturingMockProvider {
        system_prompts: Mutex::new(Vec::new()),
        tools: Mutex::new(Vec::new()),
    });
    let (approval, policy, _approval_rx, _mode) =
        crate::approval::build_live_approval("auto", None);
    // Production-shaped: the model store is always Some in `main` and is
    // what registers `current_model` (a roster name the child kit inherits).
    let model_store = Arc::new(tokio::sync::Mutex::new(
        crate::model::store::ModelStore::new(
            crate::model::config::ModelConfig {
                base_url: Some("https://api.example.com/v1".to_string()),
                api_key: Some("sk-test".to_string()),
                protocol: Some("openai".to_string()),
                main: crate::model::config::TierConfig::Simple("mock-model".to_string()),
                lite: None,
                advanced: None,
                model: None,
                scene_tiers: None,
                fallback: None,
                update: Default::default(),
                ui: Default::default(),
                code_exec: Default::default(),
                agent: Default::default(),
            },
            provider.clone() as Arc<dyn LlmProvider>,
        ),
    ));
    let (agent, _resolver, _telemetry, _bg, _canvas) = crate::agent::build::build_with_code_exec(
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
        Some(TokenBudgetOptions {
            budget: 210_000,
            retention_days: 30,
            base_dir: tmp.path().to_path_buf(),
            session_id: "child-spawn".to_string(),
        }),
        Some(model_store),
        None,
        None,
        Default::default(),
        crate::agent::faces::FaceProfile::face_default(),
        None,
    )
    .await
    .unwrap();

    let spawn = {
        let registry = agent.runtime().tools_mut();
        let guard = registry.read().await;
        guard
            .get("spawn_agent")
            .expect("the multi-agent family registers at build end")
    };

    for (i, kind) in [None, Some("write")].into_iter().enumerate() {
        let mut args = json!({
            "task_name": format!("probe-{i}"),
            "task": "Reply with exactly: done."
        });
        if let Some(k) = kind {
            args["tools"] = json!(k);
        }
        let out = spawn
            .call(&args, &phi_agent::ToolContext::for_test())
            .await
            .expect("the spawn call itself must not error");
        let text = out
            .iter()
            .map(|c| format!("{c:?}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("Agent spawned successfully"),
            "kind={kind:?} must spawn — the child face may only promise tools the \
             delivery seam can hand over (20261210_3244686c): {text}"
        );
        assert!(
            !text.contains("not registered"),
            "kind={kind:?}: a promised-but-undeliverable tool leaked into the kit: {text}"
        );
    }
}
