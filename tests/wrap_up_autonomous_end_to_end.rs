//! End to end: the wrap-up nudge is a product choice, and the CLI decides it.
//!
//! `phimint --autonomous` keeps the nudge out of a one-shot run entirely —
//! thirty silent turns and it never speaks (session swe-ds-6690 lost real
//! work to that nudge). Without the flag the same run fires exactly once at
//! the measured window; `--wrap-up-nudge <N>` moves the window.
//!
//! The test drives the real resolution (`Cli` → `WrapUpNudgeConfig::resolve`)
//! into the real `build_with_code_exec` mount — the same two hops `main.rs`
//! makes — and watches what the provider actually receives.

use std::sync::{Arc, Mutex};

use clap::Parser;
use phi_agent::llm_trait::{
    Capabilities, ChatMessage, ChatRequest, ChatResponse, ChatStream, FinishReason, LlmError,
    LlmProvider, ProviderInfo, StreamChunk, UsageInfo,
};
use serde_json::json;

use phimint::agent::wrap_up::WrapUpNudgeConfig;
use phimint::cli::Cli;

/// The nudge's self-identifying header — the one string that marks a request
/// as nudged (the copy itself is pinned in wrap_up's own tests).
const NUDGE_MARKER: &str = "[wrap-up]";

const FINAL_REPORT: &str = "The workspace pass is finished and the summary follows. \
Every file in the task set was read in order, the findings line up with the \
requested scope, and nothing was left half-checked. This sentence pads the \
report past the judge-skip threshold so the run ends on its own instead of \
asking a judge about a one-word answer.";

/// A provider that plays one scripted session: `silent_turns` tool-call turns
/// with no reply text (each reads its own file, so no repeat-tool fingerprint
/// ever accumulates), then one long text answer that ends the run. Records
/// every request's message texts so the test can see what the model saw.
struct SilentRunProvider {
    silent_turns: usize,
    requests: Mutex<Vec<Vec<String>>>,
}

impl SilentRunProvider {
    fn new(silent_turns: usize) -> Self {
        Self {
            silent_turns,
            requests: Mutex::new(Vec::new()),
        }
    }

    /// Index of the first request carrying the wrap-up nudge, if any.
    fn first_nudge_request(&self) -> Option<usize> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .position(|msgs| msgs.iter().any(|m| m.contains(NUDGE_MARKER)))
    }

    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    fn record(&self, request: &ChatRequest) {
        self.requests
            .lock()
            .unwrap()
            .push(request.messages.iter().map(message_text).collect());
    }
}

fn message_text(message: &ChatMessage) -> String {
    match message {
        ChatMessage::System { content, .. }
        | ChatMessage::User { content, .. }
        | ChatMessage::Assistant {
            content: Some(content),
            ..
        } => content.clone(),
        _ => String::new(),
    }
}

fn silent_turn(call_index: usize) -> Result<StreamChunk, LlmError> {
    Ok(StreamChunk::ToolCall(json!({
        "delta": { "tool_calls": [
            { "index": 0, "id": format!("call_{call_index}"), "function": {
                "name": "Read",
                "arguments": json!({"path": format!("f{call_index:02}.txt")}).to_string()
            } }
        ] }
    })))
}

#[async_trait::async_trait]
impl LlmProvider for SilentRunProvider {
    async fn stream(&self, request: ChatRequest) -> Result<ChatStream, LlmError> {
        self.record(&request);
        let call_index = self.requests.lock().unwrap().len() - 1;
        let chunks: Vec<Result<StreamChunk, LlmError>> = if call_index < self.silent_turns {
            vec![
                silent_turn(call_index),
                Ok(StreamChunk::Stop {
                    finish_reason: Some("tool_calls".to_string()),
                }),
            ]
        } else {
            vec![
                Ok(StreamChunk::Text(FINAL_REPORT.to_string())),
                Ok(StreamChunk::Stop {
                    finish_reason: Some("stop".to_string()),
                }),
            ]
        };
        Ok(ChatStream::new(Box::pin(futures_util::stream::iter(
            chunks,
        ))))
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatResponse, LlmError> {
        self.record(&request);
        Ok(ChatResponse {
            content: FINAL_REPORT.to_string(),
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
            name: "silent-run-mock".to_string(),
            model: "mock-model".to_string(),
            version: None,
        }
    }
}

/// One scripted session, booted the way `main.rs` boots: parse the real CLI,
/// load the profile, resolve the wrap-up config, and mount the real agent
/// stack.
async fn run_silent_session(args: &[&str], silent_turns: usize) -> Arc<SilentRunProvider> {
    let cli = Cli::try_parse_from(std::iter::once("phimint").chain(args.iter().copied()))
        .expect("the CLI surface parses");
    let profile =
        phimint::agent::faces::FaceProfile::load(cli.profile.as_deref().unwrap_or("face-default"))
            .expect("the profile loads");
    let wrap_up = WrapUpNudgeConfig::resolve(
        cli.wrap_up_nudge,
        cli.autonomous,
        profile.behavior().wrap_up_nudge,
        None,
    );

    let workspace = tempfile::tempdir().unwrap();
    for i in 0..silent_turns {
        std::fs::write(
            workspace.path().join(format!("f{i:02}.txt")),
            format!("line {i}\n"),
        )
        .unwrap();
    }
    let skills = tempfile::tempdir().unwrap();
    let (approval, policy, _rx, _mode) = phimint::approval::build_live_approval("auto", None);
    let provider = Arc::new(SilentRunProvider::new(silent_turns));

    let (agent, ..) = phimint::agent::build_with_code_exec(
        phimint::model::config::CodeExecMode::Tool,
        None,
        provider.clone(),
        approval,
        policy,
        1_000,
        workspace.path().to_path_buf(),
        1024,
        "low",
        "mock-model".to_string(),
        vec![skills.path().join("skills")],
        None,
        None,
        None,
        wrap_up,
        profile,            // the face this session boots
        None,               // ttfb_timeout: the shipped default
        None,               // max_turns: the shipped backstop
        None,               // throttle (off in tests)
        Default::default(), // watchdog (design defaults)
        false,              // red_test_guard (off in tests)
        false,              // eval_guard (off in tests)
    )
    .await
    .expect("agent build");

    let session = agent.create_session().await;
    agent
        .run_turn(
            session,
            "Read the workspace files in order and finish the task.",
            |_ev| Ok(()),
        )
        .await
        .expect("the turn runs");

    provider
}

/// protects: `--autonomous` silences the wrap-up nudge for a whole one-shot
/// run — thirty silent turns and not one request carries the nudge.
/// fails_when: the flag is parsed but never reaches the middleware mount (the
/// nudge appears at request 21, exactly where the default window puts it).
/// no_claim: the nudge's copy (wrap_up tests) or the counter arithmetic
/// (wrap_up tests pin `window_turns: 3`/`2`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn autonomous_keeps_the_wrap_up_nudge_out_of_a_thirty_turn_silent_run() {
    let provider = run_silent_session(&["--autonomous"], 30).await;
    assert_eq!(
        provider.first_nudge_request(),
        None,
        "--autonomous: no request may carry the nudge ({} requests)",
        provider.request_count()
    );
    assert!(
        provider.request_count() >= 30,
        "the silent stretch must actually run long enough to trip the default window"
    );
}

/// protects: without the flag the behavior is what it is today — one nudge
/// per user message, at the measured window of 20 silent turns, and the copy
/// it carries is the advisory one (no stop command). fails_when: the default
/// window drifts, the nudge disappears entirely, or the ordered-stop copy
/// rides along. no_claim: the exact sentence (wrap_up pins the phrases).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_flag_the_nudge_fires_once_at_the_measured_window() {
    let provider = run_silent_session(&[], 30).await;
    assert_eq!(
        provider.first_nudge_request(),
        Some(20),
        "the default window is 20 silent turns"
    );
    let nudged = provider.requests.lock().unwrap();
    let carrier = nudged[20]
        .iter()
        .find(|m| m.contains(NUDGE_MARKER))
        .expect("request 20 carries the nudge");
    assert!(
        !carrier.contains("never with new work"),
        "the wired copy must not order a stop: {carrier}"
    );
}

/// protects: `--wrap-up-nudge <N>` moves the window for this run — the same
/// mount, a different threshold. fails_when: the flag is parsed and dropped
/// (the nudge still waits for 20). no_claim: `off`/`0` spelling (cli and
/// wrap_up tests own those).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_wrap_up_nudge_flag_moves_the_window() {
    let provider = run_silent_session(&["--wrap-up-nudge", "3"], 10).await;
    assert_eq!(
        provider.first_nudge_request(),
        Some(3),
        "the third silent turn is the window `--wrap-up-nudge 3` asks for"
    );
}
