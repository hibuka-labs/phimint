//! Tool-face e2e wire pin: a real edit through the engine must NOT grow the
//! next request's tools array — code checks are a hidden push layer, and
//! older withdrawn tools (Diagnostics/CurrentModel) never appear. The script
//! drives one `Edit` call and then stops; the captured requests show the face
//! before and after the event.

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

/// protects: an edit grows no tool on the wire and the withdrawn
/// Diagnostics/CurrentModel names stay absent. fails_when: a write mounts a
/// hidden code-check tool or a retired name resurrects on the face.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_does_not_grow_the_tool_face() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("out.txt");
    let write_args = json!({"path": target.to_string_lossy(), "mode": "write",
                            "content": "hello", "purpose": "test fixture write"});

    let provider = Arc::new(ScriptedProvider::new(vec![
        vec![
            tool_call_chunk("call_1", "Edit", write_args),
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

    for gone in ["Diagnostics", "CurrentModel"] {
        assert!(
            !before.iter().any(|n| n == gone) && !after.iter().any(|n| n == gone),
            "`{gone}` is withdrawn and must never ride the wire: before={before:?} after={after:?}"
        );
    }
    assert_eq!(
        before, after,
        "an edit mounts nothing; hidden checks stay off the face"
    );
    assert!(
        target.exists(),
        "the scripted Edit write must have executed"
    );
    // And the trigger bucket never leaks names before their own event.
    for never in ["Task", "History", "Memory"] {
        assert!(
            !after.iter().any(|n| n == never),
            "`{never}` must stay off the wire until its own event: {after:?}"
        );
    }
}
