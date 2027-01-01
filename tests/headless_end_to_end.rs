//! Headless mode end to end: the real engine, the real bookkeeping, the
//! `finish_reason` contract.
//!
//! Drives `phi_agent_tui::run_headless` against an agent built by the real
//! `build_with_code_exec` (scripted mock provider): one turn, then the three
//! files the TUI's turn runner also writes — `messages.jsonl`,
//! `turn_001.jsonl`, `session_metrics.json`. Plus the two failure contracts:
//! a wall-clock timeout reports `timeout` and still lands its partial
//! trajectory, and a `--max-turns` cap actually reaches the engine.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use phi_agent::llm_trait::{
    Capabilities, ChatRequest, ChatResponse, ChatStream, FinishReason, LlmError, LlmProvider,
    ProviderInfo, StreamChunk, UsageInfo,
};
use serde_json::json;

use phimint::agent::faces::FaceProfile;
use phimint::model::config::CodeExecMode;

/// Mock LLM: `stream()` pops the next scripted response; when the script is
/// exhausted it answers with a short final text. `hang_after` makes every
/// call after that index block forever — the timeout test's trigger.
struct ScriptedProvider {
    script: Mutex<std::vec::IntoIter<Vec<StreamChunk>>>,
    hang_after: Option<usize>,
    calls: Mutex<usize>,
}

impl ScriptedProvider {
    fn new(script: Vec<Vec<StreamChunk>>) -> Self {
        Self {
            script: Mutex::new(script.into_iter()),
            hang_after: None,
            calls: Mutex::new(0),
        }
    }

    fn hanging() -> Self {
        Self {
            script: Mutex::new(Vec::new().into_iter()),
            hang_after: Some(0),
            calls: Mutex::new(0),
        }
    }
}

#[async_trait::async_trait]
impl LlmProvider for ScriptedProvider {
    async fn stream(&self, _request: ChatRequest) -> Result<ChatStream, LlmError> {
        let n = {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            *calls - 1
        };
        if let Some(after) = self.hang_after
            && n >= after
        {
            // Never resolves — the cancellation token is the only way out.
            std::future::pending::<()>().await;
        }
        let chunks: Vec<Result<StreamChunk, LlmError>> = self
            .script
            .lock()
            .unwrap()
            .next()
            .unwrap_or_else(|| final_text("done"))
            .into_iter()
            .map(Ok)
            .collect();
        Ok(ChatStream::new(Box::pin(futures_util::stream::iter(
            chunks,
        ))))
    }

    async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, LlmError> {
        Ok(ChatResponse {
            content: "done".to_string(),
            reasoning_content: None,
            thinking_signature: None,
            tool_calls: vec![],
            usage: UsageInfo::default(),
            finish_reason: FinishReason::Stop,
            raw: None,
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            supports_streaming: true,
            supports_tools: true,
            ..Default::default()
        }
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            name: "mock".to_string(),
            model: "mock-model".to_string(),
            version: None,
        }
    }
}

fn final_text(s: &str) -> Vec<StreamChunk> {
    vec![
        StreamChunk::Text(s.to_string()),
        StreamChunk::Stop {
            finish_reason: Some("stop".to_string()),
        },
    ]
}

fn tool_call(id: &str, name: &str, args: serde_json::Value) -> Vec<StreamChunk> {
    vec![
        StreamChunk::ToolCall(json!({
            "delta": { "tool_calls": [
                { "index": 0, "id": id, "function": { "name": name, "arguments": args.to_string() } }
            ] }
        })),
        StreamChunk::Stop {
            finish_reason: Some("tool_calls".to_string()),
        },
    ]
}

/// Boot the real stack with one scripted provider, in an isolated workspace
/// and base dir.
async fn boot(
    provider: Arc<dyn LlmProvider>,
    session_id: &str,
    max_turns: Option<u32>,
) -> (
    Arc<phi_agent::PhiAgent>,
    phi_agent::SessionContext,
    phi_agent::SessionId,
    tempfile::TempDir,
    tempfile::TempDir,
) {
    let workspace = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let (approval, policy, _rx, _mode) = phimint::approval::build_live_approval("auto", None);
    let (agent, ..) = phimint::agent::build_with_code_exec(
        CodeExecMode::Tool,
        None,
        provider,
        approval,
        policy,
        1_000,
        workspace.path().to_path_buf(),
        1024,
        "low",
        "mock-model".to_string(),
        vec![],
        Some(phimint::agent::TokenBudgetOptions {
            budget: 210_000,
            retention_days: 30,
            base_dir: base.path().to_path_buf(),
            session_id: session_id.to_string(),
        }),
        None,
        None,
        Default::default(),
        FaceProfile::face_lite(),
        None,
        max_turns,
        None,               // throttle (off in tests)
        Default::default(), // watchdog (design defaults)
        false,              // red_test_guard (off in tests)
        false,              // eval_guard (off in tests)
    )
    .await
    .expect("agent build");

    let session_ctx =
        phi_agent::resolve_session(Some(session_id), base.path()).expect("resolve session");
    let session = agent.create_session().await;
    (Arc::new(agent), session_ctx, session, workspace, base)
}

/// protects: one headless turn drives the real engine, returns `idle`, and
/// lands all three bookkeeping files the TUI's turn runner writes — so a
/// benchmark collecting `session_metrics.json` / `messages.jsonl` works the
/// same way headless as under the TUI. fails_when: the headless runner
/// forgets one of the writes, or the finish mapping is wrong.
/// no_claim: the TUI path (its own tests own it).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_turn_writes_the_three_bookkeeping_files() {
    let provider = Arc::new(ScriptedProvider::new(vec![final_text("all done")]));
    let (agent, ctx, session, _ws, _base) = boot(provider, "headless-e2e-ok", None).await;

    let outcome =
        phi_agent_tui::run_headless(agent, session, &ctx, "Phimint", "say hi", None).await;

    assert_eq!(outcome.finish_reason, phi_agent_tui::HeadlessFinish::Idle);
    assert!(!outcome.timed_out);
    assert!(outcome.error.is_none(), "{:?}", outcome.error);
    assert!(outcome.turns >= 1, "telemetry counted the turn");
    assert!(outcome.duration_s >= 0.0);
    assert_eq!(outcome.session_dir, ctx.session_dir);

    let dir = &ctx.session_dir;
    assert!(
        dir.join("messages.jsonl").is_file(),
        "messages.jsonl landed"
    );
    assert!(dir.join("turn_001.jsonl").is_file(), "turn log landed");
    assert!(
        dir.join("session_metrics.json").is_file(),
        "session_metrics.json landed"
    );

    let messages = std::fs::read_to_string(dir.join("messages.jsonl")).unwrap();
    assert!(messages.contains("say hi"), "user message persisted");
    assert!(messages.contains("all done"), "assistant reply persisted");

    let metrics: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("session_metrics.json")).unwrap())
            .unwrap();
    assert_eq!(metrics["total_turns"], outcome.turns);
    assert_eq!(metrics["total_tool_calls"], outcome.tool_calls);
}

/// protects: a tool-using run still ends `idle` and records the tool call in
/// the metrics — the headless runner is not text-only. fails_when: the
/// bookkeeping drops the tool round, or the run never reaches its final text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_round_is_counted_and_still_ends_idle() {
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("hello.txt");
    std::fs::write(&file, "hi").unwrap();
    let provider = Arc::new(ScriptedProvider::new(vec![
        tool_call("call_1", "Read", json!({"path": file.to_str().unwrap()})),
        final_text("read it"),
    ]));
    let (agent, ctx, session, _ws, _base) = boot(provider, "headless-e2e-tool", None).await;

    let outcome =
        phi_agent_tui::run_headless(agent, session, &ctx, "Phimint", "read the file", None).await;

    assert_eq!(outcome.finish_reason, phi_agent_tui::HeadlessFinish::Idle);
    let messages = std::fs::read_to_string(ctx.session_dir.join("messages.jsonl")).unwrap();
    assert!(
        messages.contains("\"Tool\""),
        "tool result persisted: {messages}"
    );
    assert!(
        !messages.contains("not registered"),
        "the tool must really execute (a not-found round proves nothing): {messages}"
    );

    // 冒烟点 3（自动化）: the turn log's tool events carry their own time —
    // timestamp/duration_ms/status land on tool_call_finished.
    let turn_log = std::fs::read_to_string(ctx.session_dir.join("turn_001.jsonl")).unwrap();
    let finished = turn_log
        .lines()
        .find(|l| l.contains("\"tool_call_finished\""))
        .unwrap_or_else(|| panic!("the tool round leaves a finished row; log:\n{turn_log}"));
    let v: serde_json::Value = serde_json::from_str(finished).unwrap();
    assert!(
        v["timestamp"].as_str().is_some(),
        "finished row carries its time: {finished}"
    );
    assert!(
        v["duration_ms"].is_number(),
        "finished row carries the wall duration: {finished}"
    );
    assert_eq!(
        v["status"], "ok",
        "finished row names its status: {finished}"
    );
    assert_eq!(outcome.tool_calls, 1, "one tool call counted");
}

/// protects: a wall-clock deadline cancels the run and reports `timeout`, and
/// the partial trajectory is still on disk. fails_when: the timeout either
/// never returns (hang) or lands with no `messages.jsonl` (evidence lost).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wall_clock_timeout_reports_timeout_and_keeps_partial_trace() {
    let provider = Arc::new(ScriptedProvider::hanging());
    let (agent, ctx, session, _ws, _base) = boot(provider, "headless-e2e-timeout", None).await;

    let outcome = phi_agent_tui::run_headless(
        agent,
        session,
        &ctx,
        "Phimint",
        "do work",
        Some(Duration::from_millis(200)),
    )
    .await;

    assert_eq!(
        outcome.finish_reason,
        phi_agent_tui::HeadlessFinish::Timeout
    );
    assert!(outcome.timed_out);
    assert!(outcome.error.is_none());
    assert!(
        ctx.session_dir.join("messages.jsonl").is_file(),
        "partial trajectory persisted on timeout"
    );
}

/// protects: `max_turns` reaches the engine — two tool rounds under a
/// one-turn cap end `max_turns`, not `idle`. fails_when: the builder still
/// hardcodes 256 (the cap is accepted as an argument and dropped).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_turns_reaches_the_engine() {
    let provider = Arc::new(ScriptedProvider::new(vec![
        tool_call("call_1", "ListFiles", json!({"path": "."})),
        tool_call("call_2", "ListFiles", json!({"path": "."})),
        final_text("done"),
    ]));
    let (agent, ctx, session, _ws, _base) = boot(provider, "headless-e2e-maxturns", Some(1)).await;

    let outcome = phi_agent_tui::run_headless(agent, session, &ctx, "Phimint", "go on", None).await;

    assert_eq!(
        outcome.finish_reason,
        phi_agent_tui::HeadlessFinish::MaxTurns,
        "the one-turn cap must end the run as max_turns"
    );
}
