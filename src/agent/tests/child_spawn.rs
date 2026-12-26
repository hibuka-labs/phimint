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
    // Production-shaped: the model store is always Some in `main`, so the
    // identity stamp rides every request exactly as it does in production.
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
    let (agent, _resolver, _telemetry, _bg, _canvas, _face) =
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
            Some(TokenBudgetOptions {
                budget: 210_000,
                retention_days: 30,
                base_dir: tmp.path().to_path_buf(),
                session_id: "child-spawn".to_string(),
            }),
            Some(model_store),
            None,
            Default::default(),
            crate::agent::faces::FaceProfile::face_default(),
            None,
            None,
            None,  // throttle (off in tests)
            false, // red_test_guard (off in tests)
        )
        .await
        .unwrap();

    let (spawn, notes_tool, task_tool) = {
        let registry = agent.runtime().tools_mut();
        let guard = registry.read().await;
        for old in [
            "SpawnAgent",
            "SendMessage",
            "ListAgents",
            "CloseAgent",
            "NotesRead",
            "NotesWrite",
            "WriteHandoff",
            "TaskOutput",
            "TaskInput",
            "TaskCancel",
        ] {
            assert!(
                guard.get(old).is_none(),
                "retired tool `{old}` must not stay registered"
            );
        }
        (
            guard
                .get("Agent")
                .expect("the multi-agent family registers at build end"),
            guard.get("Notes").expect("Notes registers for this face"),
            guard.get("Task").expect("Task registers for this face"),
        )
    };

    // Smoke the merged action dispatch through the real wired tools.
    let notes_out = notes_tool
        .call(
            &json!({"action": "read"}),
            &phi_agent::ToolContext::for_test(),
        )
        .await
        .expect("Notes action=read must dispatch");
    let notes_text = notes_out
        .iter()
        .map(|c| format!("{c:?}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        notes_text.contains("no notes yet") || notes_text.contains(".md"),
        "Notes read returns the list or empty marker: {notes_text}"
    );
    let task_out = task_tool
        .call(
            &json!({"action": "output", "task_id": "bg_missing"}),
            &phi_agent::ToolContext::for_test(),
        )
        .await
        .expect("Task action=output must dispatch");
    let task_text = task_out
        .iter()
        .map(|c| format!("{c:?}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        task_text.contains("not_found"),
        "Task output for a missing id returns the not_found envelope: {task_text}"
    );

    for (i, kind) in [None, Some("write")].into_iter().enumerate() {
        let mut args = json!({
            "action": "spawn",
            "purpose": "child face probe",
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

/// protects: a child's menu mirrors the host's face — the kit may only
/// promise names the profile declares. A custom `--profile` face that keeps
/// `Agent` while dropping roster names (`WebFetch`, `ViewImage`,
/// `RepoMap`, …) must still spawn: the whitelist is trimmed to the
/// face instead of dying in the whitelist validation. fails_when=a spawn
/// dies with "Tool '…' not registered" for a name the face never declared
/// (20261210_3244686c's failure, one face narrower). why_new=faces are
/// configurable now. no_claim=what the child does with the trimmed kit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_kit_only_promises_names_on_the_face() {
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
    // A lean face: `Agent` stays, every roster name outside this set
    // (ViewImage / WebFetch / Skill / RepoMap / …) is gone.
    let lean = Arc::new(
        crate::agent::faces::FaceProfile::from_value(
            "lean",
            &json!({
                "name": "lean",
                "tools": {
                    "resident": ["Read", "Edit",
                                 "Shell", "Agent"],
                    "deferred": [],
                    "triggered": []
                },
                "triggers": []
            }),
        )
        .unwrap(),
    );
    let (agent, _resolver, _telemetry, _bg, _canvas, _face) =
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
            Some(TokenBudgetOptions {
                budget: 210_000,
                retention_days: 30,
                base_dir: tmp.path().to_path_buf(),
                session_id: "child-spawn-lean".to_string(),
            }),
            Some(model_store),
            None,
            Default::default(),
            lean,
            None,
            None,
            None,  // throttle (off in tests)
            false, // red_test_guard (off in tests)
        )
        .await
        .unwrap();

    let spawn = {
        let registry = agent.runtime().tools_mut();
        let guard = registry.read().await;
        guard
            .get("Agent")
            .expect("a face that names spawn_agent gets the family")
    };
    let out = spawn
        .call(
            &json!({
                "action": "spawn",
                "purpose": "lean face probe",
                "task_name": "probe-lean",
                "task": "Reply with exactly: done."
            }),
            &phi_agent::ToolContext::for_test(),
        )
        .await
        .expect("the spawn call itself must not error");
    let text = out
        .iter()
        .map(|c| format!("{c:?}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains("Agent spawned successfully"),
        "a lean face must still spawn — the kit mirrors the face: {text}"
    );
    assert!(
        !text.contains("not registered"),
        "the kit promised a name the lean face never declared: {text}"
    );
}
