//! Trigger-bucket e2e wire pin (tool-adjustment-design §4.2): a real write
//! through the engine must grow the NEXT request's tools array by exactly the
//! verify bucket — the mechanism's whole point is that this happens without
//! the model asking. The script drives one `write_file` call and then stops,
//! and the captured requests show the face before and after the event.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_base::llm_trait::{
    Capabilities, ChatRequest, ChatResponse, ChatStream, FinishReason, LlmError, LlmProvider,
    ProviderInfo, StreamChunk, UsageInfo,
};
use serde_json::{Value, json};

/// One scripted model response: the chunks the engine will consume.
type Script = Vec<Result<StreamChunk, LlmError>>;

struct ScriptedProvider {
    /// The tools array of every request, in order — the pin reads these.
    tools_per_request: Mutex<Vec<Vec<Value>>>,
    scripts: Mutex<VecDeque<Script>>,
}

impl ScriptedProvider {
    fn new(scripts: Vec<Script>) -> Self {
        Self {
            tools_per_request: Mutex::new(Vec::new()),
            scripts: Mutex::new(scripts.into()),
        }
    }

    fn record(&self, request: &ChatRequest) {
        self.tools_per_request
            .lock()
            .unwrap()
            .push(request.tools.clone());
    }
}

#[async_trait::async_trait]
impl LlmProvider for ScriptedProvider {
    async fn stream(&self, request: ChatRequest) -> Result<ChatStream, LlmError> {
        self.record(&request);
        let chunks = self
            .scripts
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| vec![Ok(StreamChunk::Text("done".to_string()))]);
        Ok(ChatStream::new(Box::pin(futures_util::stream::iter(
            chunks,
        ))))
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatResponse, LlmError> {
        self.record(&request);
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

fn tool_call_chunk(id: &str, name: &str, args: Value) -> Result<StreamChunk, LlmError> {
    Ok(StreamChunk::ToolCall(json!({
        "delta": { "tool_calls": [
            { "index": 0, "id": id, "function": { "name": name, "arguments": args.to_string() } }
        ] }
    })))
}

fn names_of(tools: &[Value]) -> Vec<String> {
    tools
        .iter()
        .map(|d| d["function"]["name"].as_str().unwrap().to_string())
        .collect()
}

/// protects: the trigger table's write-path leg end to end — the request the
/// provider sees AFTER a successful write carries the verify bucket, and the
/// request before it does not. fails_when=the mount happens only in the
/// policy's head (no wire consequence) or leaks into the pre-event face.
/// why_new=the mechanism is new (design §3.1). seam=engine loop -> wire;
/// no_claim=about pty/rotation legs (unit tests own those).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_write_grows_the_next_requests_tool_face() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("out.txt");
    let write_args =
        json!({"path": target.to_string_lossy(), "content": "hello", "overwrite": true});

    let provider = Arc::new(ScriptedProvider::new(vec![
        vec![
            tool_call_chunk("call_1", "write_file", write_args),
            Ok(StreamChunk::Stop {
                finish_reason: Some("tool_calls".to_string()),
            }),
        ],
        vec![
            Ok(StreamChunk::Text("done".to_string())),
            Ok(StreamChunk::Stop {
                finish_reason: Some("stop".to_string()),
            }),
        ],
    ]));
    let (approval, policy, _approval_rx, _mode) =
        crate::approval::build_live_approval("auto", None);
    let (agent, _resolver, _telemetry, _bg_registry, _canvas_activity, _face) =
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
            Default::default(),
            crate::agent::faces::FaceProfile::face_default(), // profile: the shipped face
            None,                                             // ttfb_timeout: the shipped default
            None,                                             // max_turns: the shipped backstop
            None,                                             // throttle (off in tests)
        )
        .await
        .unwrap();

    let session = agent.create_session().await;
    agent
        .run_turn(session, "write the file", |_ev| Ok(()))
        .await
        .unwrap();

    let requests = provider.tools_per_request.lock().unwrap().clone();
    assert!(
        requests.len() >= 2,
        "the script drives a tool call and then a second request (got {})",
        requests.len()
    );
    let before = names_of(&requests[0]);
    let after = names_of(&requests[1]);

    assert!(
        !before.iter().any(|n| n == "verify" || n == "diagnostics"),
        "the pre-event face must not carry the verify bucket: {before:?}"
    );
    for must in ["verify", "diagnostics"] {
        assert!(
            after.iter().any(|n| n == must),
            "the write must mount `{must}` on the next request: {after:?}"
        );
    }
    // The bucket rides as a pair (one event, one cache break — design §4.4's
    // 打包一次生效), and the event really happened.
    assert!(
        target.exists(),
        "the scripted write_file must have executed for the trigger to fire"
    );
    // And the trigger bucket never leaks the named-only set onto the face.
    for never in ["task_output", "history", "memory_write"] {
        assert!(
            !after.iter().any(|n| n == never),
            "`{never}` must stay off the wire until its own event: {after:?}"
        );
    }
}
