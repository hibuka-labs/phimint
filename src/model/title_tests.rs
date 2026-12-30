//! Tests for the session title generator.
//!
//! Split out of `title.rs` under the 1000-line ceiling. The seam is the
//! product's: the title a human scans a session list by, and the pending
//! marker that carries that promise across a restart.
//!
//! The provider is a stub that answers with a fixed title and records the
//! prompt it was handed — the same shape as the recording provider in
//! `src/model/lite_pin.rs`.

use std::path::Path;
use std::sync::{Arc, Mutex};

use phi_agent::llm_trait::{
    Capabilities, ChatRequest, ChatResponse, ChatStream, FinishReason, LlmError, LlmProvider,
    ProviderInfo, UsageInfo,
};

use super::*;

/// A provider stub that answers with a fixed title and records every prompt.
struct RecordingProvider {
    /// What `chat` answers with: the literal title, or the failure.
    reply: Result<String, LlmError>,
    /// The prompt of every `chat` call, in order.
    prompts: Mutex<Vec<String>>,
}

impl RecordingProvider {
    /// A provider that answers every call with `reply`.
    fn answering(reply: &str) -> Arc<RecordingProvider> {
        Arc::new(RecordingProvider {
            reply: Ok(reply.to_string()),
            prompts: Mutex::new(Vec::new()),
        })
    }

    /// A provider that fails the way a dead endpoint does.
    fn failing() -> Arc<RecordingProvider> {
        Arc::new(RecordingProvider {
            reply: Err(LlmError::api(500, "title stub is down")),
            prompts: Mutex::new(Vec::new()),
        })
    }

    /// The prompt of the last call (empty when the model was never called).
    fn last_prompt(&self) -> String {
        self.prompts
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
    }

    /// How many times the model was called.
    fn calls(&self) -> usize {
        self.prompts.lock().unwrap().len()
    }
}

#[async_trait::async_trait]
impl LlmProvider for RecordingProvider {
    async fn stream(&self, _request: ChatRequest) -> Result<ChatStream, LlmError> {
        Err(LlmError::api(500, "title stub does not stream"))
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatResponse, LlmError> {
        let prompt = request
            .messages
            .iter()
            .filter_map(|m| match m {
                LlmChatMessage::User { content, .. } => Some(content.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.prompts.lock().unwrap().push(prompt);
        match &self.reply {
            Ok(text) => Ok(ChatResponse {
                content: text.clone(),
                reasoning_content: None,
                thinking_signature: None,
                tool_calls: vec![],
                usage: UsageInfo::default(),
                finish_reason: FinishReason::Stop,
                raw: None,
            }),
            Err(e) => Err(e.clone()),
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            name: "title-stub".to_string(),
            model: "title-stub".to_string(),
            version: None,
        }
    }
}

/// A provider that stalls at the model call until the test releases it, and
/// reports when the call has been entered. Both halves are optional.
struct GatedProvider {
    /// Fires once when `chat` is entered.
    entered: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    /// `chat` waits on this until the test drops the sending half.
    gate: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
}

impl GatedProvider {
    /// A provider that announces its first call and then stalls on `gate`.
    fn new(
        entered: Option<tokio::sync::oneshot::Sender<()>>,
        gate: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> Arc<GatedProvider> {
        Arc::new(GatedProvider {
            entered: Mutex::new(entered),
            gate: Mutex::new(gate),
        })
    }
}

#[async_trait::async_trait]
impl LlmProvider for GatedProvider {
    async fn stream(&self, _request: ChatRequest) -> Result<ChatStream, LlmError> {
        Err(LlmError::api(500, "title stub does not stream"))
    }

    async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, LlmError> {
        let entered = self.entered.lock().unwrap().take();
        let gate = self.gate.lock().unwrap().take();
        if let Some(tx) = entered {
            let _ = tx.send(());
        }
        if let Some(rx) = gate {
            let _ = rx.await;
        }
        Ok(ChatResponse {
            content: "Gated title".to_string(),
            reasoning_content: None,
            thinking_signature: None,
            tool_calls: vec![],
            usage: UsageInfo::default(),
            finish_reason: FinishReason::Stop,
            raw: None,
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            name: "title-gate".to_string(),
            model: "title-gate".to_string(),
            version: None,
        }
    }
}

/// A session directory whose `messages.jsonl` holds the given user texts.
fn session_with_messages(dir: &Path, texts: &[&str]) {
    std::fs::create_dir_all(dir).unwrap();
    let lines: Vec<String> = texts
        .iter()
        .map(|t| serde_json::to_string(&ChatMessage::user(*t)).unwrap())
        .collect();
    std::fs::write(dir.join("messages.jsonl"), lines.join("\n")).unwrap();
}

/// The title and the generated flag as `session_meta.json` holds them.
fn read_meta(session_dir: &Path) -> serde_json::Value {
    let raw = std::fs::read_to_string(session_dir.join("session_meta.json"))
        .expect("session_meta.json must exist");
    serde_json::from_str(&raw).expect("session_meta.json must be valid JSON")
}

/// Whether `session_meta.json` says the title is generated (missing file =
/// not generated).
fn title_generated(session_dir: &Path) -> bool {
    std::fs::read_to_string(session_dir.join("session_meta.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|meta| meta["title_generated"].as_bool())
        .unwrap_or(false)
}

// ── generate_session_title ────────────────────────────────────────────

/// protects: a session that already carries a generated title is never
/// titled again — the second pass would spend an LLM call to rename a name
/// the user already saw. fails_when: a titled session calls the model
/// again, or loses the title it had.
#[tokio::test]
async fn an_already_titled_session_is_not_titled_again() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("session_meta.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "title": "Parser fix",
            "title_generated": true,
        }))
        .unwrap(),
    )
    .unwrap();

    let provider = RecordingProvider::answering("Something else");
    let result = generate_session_title(
        provider.clone(),
        &[ChatMessage::user("fix the parser")],
        dir.path(),
    )
    .await
    .unwrap();

    assert!(!result, "an already titled session reports no new title");
    assert_eq!(
        provider.calls(),
        0,
        "a titled session must not call the model"
    );
    let meta = read_meta(dir.path());
    assert_eq!(meta["title"], "Parser fix", "the existing title survives");
}

/// protects: a conversation with no real user words gets no title — a title
/// made of machine voice (the window seed, a tool-failure notice, a
/// background wake) names nothing the user asked for. fails_when: a
/// synthetic-only session is titled, or spends a model call on it.
#[tokio::test]
async fn a_conversation_without_real_user_words_gets_no_title() {
    let dir = tempfile::tempdir().unwrap();
    let provider = RecordingProvider::answering("Window seed");
    let messages = vec![
        ChatMessage::user_synthetic("Background tasks finished"),
        ChatMessage::user_synthetic("Tool call failed"),
        ChatMessage::system("you are a coding agent"),
    ];

    let result = generate_session_title(provider.clone(), &messages, dir.path())
        .await
        .unwrap();

    assert!(!result, "machine voice is not a title");
    assert_eq!(provider.calls(), 0, "no user words means no model call");
    assert!(
        !dir.path().join("session_meta.json").exists(),
        "a session without user words gets no metadata written"
    );
}

/// protects: a successful generation lands the title in `session_meta.json`
/// with `title_generated` set — the picker reads that file, and the flag is
/// what stops a second pass. fails_when: the title is generated but never
/// persisted, or persisted without the flag.
#[tokio::test]
async fn a_generated_title_is_persisted_into_the_session_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let provider = RecordingProvider::answering("Session title generator");

    let result = generate_session_title(
        provider.clone(),
        &[ChatMessage::user("refactor the session title generator")],
        dir.path(),
    )
    .await
    .unwrap();

    assert!(result, "a generated title reports success");
    let meta = read_meta(dir.path());
    assert_eq!(meta["title"], "Session title generator");
    assert_eq!(meta["title_generated"], true);
}

/// protects: a model that fails must not leave a half-written title behind
/// — the failure is surfaced to the caller (the shell logs it), and the
/// session stays untitled so a later pass can try again. fails_when: the
/// error is swallowed, or a broken title is written to the metadata.
#[tokio::test]
async fn a_failing_provider_surfaces_the_error_and_writes_no_title() {
    let dir = tempfile::tempdir().unwrap();
    let provider = RecordingProvider::failing();

    let result = generate_session_title(
        provider.clone(),
        &[ChatMessage::user("fix the parser")],
        dir.path(),
    )
    .await;

    assert!(result.is_err(), "a dead endpoint is an error, not a title");
    assert!(
        !dir.path().join("session_meta.json").exists(),
        "a failed generation must not write a title"
    );
}

/// protects: a model that answers with nothing leaves the session untitled
/// — an empty title would show up in the picker as a blank row. fails_when:
/// an empty answer is written to `session_meta.json`.
#[tokio::test]
async fn an_empty_model_answer_leaves_the_session_untitled() {
    let dir = tempfile::tempdir().unwrap();
    let provider = RecordingProvider::answering("   \n  ");

    let result = generate_session_title(
        provider.clone(),
        &[ChatMessage::user("fix the parser")],
        dir.path(),
    )
    .await
    .unwrap();

    assert!(!result, "an empty answer is no title");
    assert!(
        !dir.path().join("session_meta.json").exists(),
        "an empty answer must not write a title"
    );
}

// ── write_pending_title_marker ────────────────────────────────────────

/// protects: the pending marker names the session that still needs a title
/// — it is the only thing that carries that promise from the session that
/// exits to the next startup. fails_when: the marker is missing, or points
/// at a different session than the one that asked for a title.
#[test]
fn the_pending_marker_names_the_session_that_needs_a_title() {
    let sessions = tempfile::tempdir().unwrap();
    let session_dir = sessions.path().join("session-2026-11-28");

    write_pending_title_marker(sessions.path(), &session_dir);

    let marker = sessions.path().join(".pending_title.json");
    assert!(marker.exists(), "the marker must be written");
    let raw = std::fs::read_to_string(&marker).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        parsed["session_dir"].as_str(),
        Some(session_dir.to_string_lossy().as_ref()),
        "the marker must name the session that needs a title"
    );
}

/// protects: a marker that cannot be written must not take the process down
/// — the marker is a convenience, and the session it names still works
/// without one. fails_when: an unwritable marker panics the caller.
#[test]
fn an_unwritable_pending_marker_is_survivable() {
    let tmp = tempfile::tempdir().unwrap();
    // A sessions root that does not exist: the write cannot succeed.
    let missing = tmp.path().join("no-such-sessions-root");
    let session_dir = tmp.path().join("session-1");

    write_pending_title_marker(&missing, &session_dir);

    assert!(
        !missing.join(".pending_title.json").exists(),
        "nothing can be written into a directory that does not exist"
    );
}

// ── process_pending_title ─────────────────────────────────────────────

/// protects: a startup with no pending marker does no work and no model
/// call — the marker is the only trigger for the deferred title pass.
/// fails_when: a missing marker still costs a model call.
#[tokio::test]
async fn a_startup_without_a_pending_marker_does_nothing() {
    let sessions = tempfile::tempdir().unwrap();
    let provider = RecordingProvider::answering("Parser fix");

    let result = process_pending_title(provider.clone(), sessions.path())
        .await
        .unwrap();

    assert!(!result, "no marker means no title");
    assert_eq!(provider.calls(), 0, "no marker means no model call");
}

/// protects: a marker that is not valid JSON is dropped, not fatal — a
/// half-written marker from a killed process must not stop the picker from
/// opening. fails_when: a corrupt marker keeps failing every startup, or
/// the startup dies on it.
#[tokio::test]
async fn a_corrupt_pending_marker_is_dropped_and_startup_continues() {
    let sessions = tempfile::tempdir().unwrap();
    let marker = sessions.path().join(".pending_title.json");
    std::fs::write(&marker, b"{ this is not json").unwrap();
    let provider = RecordingProvider::answering("Parser fix");

    let result = process_pending_title(provider.clone(), sessions.path())
        .await
        .unwrap();

    assert!(!result, "a corrupt marker titles nothing");
    assert!(
        !marker.exists(),
        "a corrupt marker must not be retried forever"
    );
    assert_eq!(provider.calls(), 0, "a corrupt marker costs no model call");
}

/// protects: a marker without a `session_dir` is dropped — the session it
/// points at is unknowable, so nothing can be titled. fails_when: the
/// marker survives and blocks every later startup.
#[tokio::test]
async fn a_pending_marker_without_a_session_dir_is_dropped() {
    let sessions = tempfile::tempdir().unwrap();
    let marker = sessions.path().join(".pending_title.json");
    std::fs::write(&marker, br#"{"note":"written by an older build"}"#).unwrap();
    let provider = RecordingProvider::answering("Parser fix");

    let result = process_pending_title(provider.clone(), sessions.path())
        .await
        .unwrap();

    assert!(!result, "a marker without a session dir titles nothing");
    assert!(!marker.exists(), "an unusable marker must not survive");
    assert_eq!(
        provider.calls(),
        0,
        "an unusable marker costs no model call"
    );
}

/// protects: a marker whose session directory is gone is dropped — the
/// session was deleted between the exit and the next startup, so there is
/// nothing left to title. fails_when: the stale marker survives and keeps
/// pointing at a dead session.
#[tokio::test]
async fn a_pending_marker_for_a_deleted_session_is_dropped() {
    let sessions = tempfile::tempdir().unwrap();
    let marker = sessions.path().join(".pending_title.json");
    let gone = sessions.path().join("session-that-was-deleted");
    std::fs::write(
        &marker,
        serde_json::to_string_pretty(&serde_json::json!({
            "session_dir": gone.to_string_lossy(),
        }))
        .unwrap(),
    )
    .unwrap();
    let provider = RecordingProvider::answering("Parser fix");

    let result = process_pending_title(provider.clone(), sessions.path())
        .await
        .unwrap();

    assert!(!result, "a deleted session has no title to generate");
    assert!(!marker.exists(), "the stale marker must be cleaned up");
    assert_eq!(provider.calls(), 0, "a dead session costs no model call");
}

/// protects: a marker that cannot be read is skipped, not fatal — startup
/// must reach the picker even when the marker file is unreadable.
/// fails_when: an unreadable marker aborts the startup pass.
#[tokio::test]
async fn an_unreadable_pending_marker_is_skipped() {
    let sessions = tempfile::tempdir().unwrap();
    // A directory where the marker file belongs: it exists, but it cannot
    // be read as a file.
    let marker = sessions.path().join(".pending_title.json");
    std::fs::create_dir_all(&marker).unwrap();
    let provider = RecordingProvider::answering("Parser fix");

    let result = process_pending_title(provider.clone(), sessions.path())
        .await
        .unwrap();

    assert!(!result, "an unreadable marker titles nothing");
    assert_eq!(
        provider.calls(),
        0,
        "an unreadable marker costs no model call"
    );
}

/// protects: a marker for a session with no transcript titles nothing — an
/// empty session has no words to name, and the marker must still be
/// cleaned up. fails_when: the marker survives a session that will never
/// have a title.
#[tokio::test]
async fn a_pending_marker_for_an_empty_session_titles_nothing() {
    let sessions = tempfile::tempdir().unwrap();
    let session_dir = sessions.path().join("session-empty");
    std::fs::create_dir_all(&session_dir).unwrap();
    let marker = sessions.path().join(".pending_title.json");
    std::fs::write(
        &marker,
        serde_json::to_string_pretty(&serde_json::json!({
            "session_dir": session_dir.to_string_lossy(),
        }))
        .unwrap(),
    )
    .unwrap();
    let provider = RecordingProvider::answering("Parser fix");

    let result = process_pending_title(provider.clone(), sessions.path())
        .await
        .unwrap();

    assert!(!result, "a session without a transcript has no title");
    assert!(!marker.exists(), "the marker must be cleaned up");
    assert_eq!(provider.calls(), 0, "no transcript means no model call");
}

/// protects: the deferred pass does the job the exit could not — it titles
/// the session the marker names and removes the marker, so the promise is
/// kept exactly once. fails_when: the marker is left behind (the title is
/// regenerated on every startup) or the title never lands.
#[tokio::test]
async fn a_valid_pending_marker_titles_the_session_and_is_removed() {
    let sessions = tempfile::tempdir().unwrap();
    let session_dir = sessions.path().join("session-pending");
    session_with_messages(&session_dir, &["fix the parser in the ingest path"]);
    let marker = sessions.path().join(".pending_title.json");
    std::fs::write(
        &marker,
        serde_json::to_string_pretty(&serde_json::json!({
            "session_dir": session_dir.to_string_lossy(),
        }))
        .unwrap(),
    )
    .unwrap();
    let provider = RecordingProvider::answering("Ingest path parser");

    let result = process_pending_title(provider.clone(), sessions.path())
        .await
        .unwrap();

    assert!(result, "the deferred pass titles the session");
    assert!(!marker.exists(), "the marker is spent once the title is in");
    assert_eq!(provider.calls(), 1, "the deferred pass titles once");
    let meta = read_meta(&session_dir);
    assert_eq!(meta["title"], "Ingest path parser");
    assert_eq!(meta["title_generated"], true);
}

/// protects: a generation that failed keeps the promise alive — the marker
/// survives the failure so the next boot's backfill tries again; a title is
/// spent only once the model has actually answered for it. fails_when: a
/// transient provider error spends the marker and the session stays
/// nameless forever.
#[tokio::test]
async fn a_failed_generation_keeps_the_marker_for_the_next_boot() {
    let sessions = tempfile::tempdir().unwrap();
    let session_dir = sessions.path().join("session-pending");
    session_with_messages(&session_dir, &["fix the parser in the ingest path"]);
    let marker = sessions.path().join(".pending_title.json");
    std::fs::write(
        &marker,
        serde_json::to_string_pretty(&serde_json::json!({
            "session_dir": session_dir.to_string_lossy(),
        }))
        .unwrap(),
    )
    .unwrap();
    let provider = RecordingProvider::failing();

    let result = process_pending_title(provider.clone(), sessions.path()).await;

    assert!(result.is_err(), "a dead endpoint is an error, not a title");
    assert!(
        marker.exists(),
        "a failed generation must keep the marker for the next boot"
    );
}

/// protects: the backfill can die mid-call (the process exits while it is
/// still talking to the model) — an aborted call must not spend the marker,
/// or the title dies with the process. fails_when: the marker is gone the
/// moment the model call has merely started.
#[tokio::test]
async fn an_aborted_backfill_keeps_the_marker_for_the_next_boot() {
    let sessions = tempfile::tempdir().unwrap();
    let session_dir = sessions.path().join("session-pending");
    session_with_messages(&session_dir, &["fix the parser in the ingest path"]);
    let marker = sessions.path().join(".pending_title.json");
    std::fs::write(
        &marker,
        serde_json::to_string_pretty(&serde_json::json!({
            "session_dir": session_dir.to_string_lossy(),
        }))
        .unwrap(),
    )
    .unwrap();
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (gate_tx, gate_rx) = tokio::sync::oneshot::channel();
    let provider = GatedProvider::new(Some(entered_tx), Some(gate_rx));

    let sessions_path = sessions.path().to_path_buf();
    let handle = tokio::spawn(async move { process_pending_title(provider, &sessions_path).await });
    entered_rx.await.expect("the model call must start");
    handle.abort();
    let _ = handle.await;

    assert!(
        marker.exists(),
        "an aborted call must keep the marker for the next boot"
    );
    drop(gate_tx);
}

// ── spawn_pending_title_backfill / await_backfill_within ──────────────

/// protects: the boot critical path never talks to the network for a title
/// — spawning hands back a handle the moment the task is queued while the
/// model call runs on its own. fails_when: spawning waits for the answer,
/// which is the startup stall this seam exists to remove.
#[tokio::test]
async fn backfill_spawn_returns_before_the_model_answers() {
    let sessions = tempfile::tempdir().unwrap();
    let session_dir = sessions.path().join("session-pending");
    session_with_messages(&session_dir, &["fix the parser in the ingest path"]);
    let marker = sessions.path().join(".pending_title.json");
    std::fs::write(
        &marker,
        serde_json::to_string_pretty(&serde_json::json!({
            "session_dir": session_dir.to_string_lossy(),
        }))
        .unwrap(),
    )
    .unwrap();
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (gate_tx, gate_rx) = tokio::sync::oneshot::channel();
    let provider = GatedProvider::new(Some(entered_tx), Some(gate_rx));

    let started = std::time::Instant::now();
    let handle = spawn_pending_title_backfill(Some(provider), sessions.path().to_path_buf());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "spawning must not wait for the model"
    );
    let handle = handle.expect("a provider means a task");

    // The work is deferred, not skipped: the call is in flight, the title
    // is not written until the model answers.
    entered_rx.await.expect("the model call must start");
    assert!(
        !title_generated(&session_dir),
        "the title lands when the model answers, not when boot runs"
    );

    drop(gate_tx);
    handle.await.expect("the backfill must finish");
    let meta = read_meta(&session_dir);
    assert_eq!(
        meta["title"], "Gated title",
        "the backfill titles the session"
    );
    assert!(!marker.exists(), "the marker is spent once the title is in");
}

/// protects: the `--resume` picker path waits for fresh names only inside
/// its budget — a slow model must not stall a human at the picker, and the
/// backfill must keep running after the budget is spent. fails_when: the
/// budget call blocks until the model answers, or the title is lost.
#[tokio::test]
async fn the_picker_budget_never_stalls_on_a_slow_model() {
    let sessions = tempfile::tempdir().unwrap();
    let session_dir = sessions.path().join("session-pending");
    session_with_messages(&session_dir, &["fix the parser in the ingest path"]);
    let marker = sessions.path().join(".pending_title.json");
    std::fs::write(
        &marker,
        serde_json::to_string_pretty(&serde_json::json!({
            "session_dir": session_dir.to_string_lossy(),
        }))
        .unwrap(),
    )
    .unwrap();
    let (gate_tx, gate_rx) = tokio::sync::oneshot::channel();
    let provider = GatedProvider::new(None, Some(gate_rx));

    let handle = spawn_pending_title_backfill(Some(provider), sessions.path().to_path_buf())
        .expect("a provider means a task");
    let finished_in_time =
        await_backfill_within(handle, std::time::Duration::from_millis(50)).await;
    assert!(!finished_in_time, "a held gate must outlive a 50ms budget");

    // The budget only stops waiting, never the work: release the gate and
    // the title still lands.
    drop(gate_tx);
    let mut titled = false;
    for _ in 0..400 {
        if title_generated(&session_dir) {
            titled = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(titled, "the backfill finishes its work after the budget");
    assert!(!marker.exists(), "the marker is spent once the title is in");
}

// ── collect_user_texts ─────────────────────────────────────────────────

/// protects: a title is made of the user's own words — the machine rows
/// (the window seed, tool-failure notices, background wakes) are the
/// runtime's voice, not the user's. fails_when: a synthetic row reaches
/// the naming prompt.
#[test]
fn synthetic_and_non_user_rows_never_reach_the_naming_prompt() {
    let messages = vec![
        ChatMessage::user("fix the parser"),
        ChatMessage::user_synthetic("Background tasks finished"),
        ChatMessage::system("you are a coding agent"),
        ChatMessage::assistant("on it"),
    ];

    let texts = collect_user_texts(&messages);

    assert_eq!(texts, vec!["fix the parser"]);
}

/// protects: the naming prompt carries the opening of the conversation, not
/// the whole of it — a long session must not blow the context of a naming
/// call. fails_when: the eleventh user message reaches the prompt.
#[test]
fn only_the_first_real_user_rows_reach_the_naming_prompt() {
    let messages: Vec<ChatMessage> = (0..12)
        .map(|i| ChatMessage::user(format!("ask {i}")))
        .collect();

    let texts = collect_user_texts(&messages);

    assert_eq!(texts.len(), 10, "the prompt takes the opening of the talk");
    assert_eq!(texts.first().copied(), Some("ask 0"));
    assert_eq!(texts.last().copied(), Some("ask 9"));
    assert!(
        !texts.iter().any(|t| t.starts_with("ask 10")),
        "the tail of a long session must not reach the naming prompt"
    );
}

// ── call_llm_for_title ─────────────────────────────────────────────────

/// protects: the naming prompt carries the naming rules and the numbered
/// conversation — the model must see both what to produce and what to name,
/// in order. fails_when: the conversation is sent without the rules, or
/// unnumbered.
#[tokio::test]
async fn the_naming_prompt_carries_the_rules_and_the_numbered_conversation() {
    let provider = RecordingProvider::answering("Parser fix");
    let texts = vec!["first ask", "second ask"];

    call_llm_for_title(provider.clone(), &texts).await.unwrap();

    let prompt = provider.last_prompt();
    assert!(
        prompt.contains(TITLE_PROMPT),
        "the naming rules must reach the model: {prompt}"
    );
    assert!(
        prompt.contains("1. first ask") && prompt.contains("2. second ask"),
        "the conversation must reach the model numbered: {prompt}"
    );
}

/// protects: a title is a name a picker can show, not a sentence — a long
/// answer is cut to the length a list row can hold. fails_when: the model
/// answer reaches the metadata at full length.
#[tokio::test]
async fn an_over_long_title_is_cut_to_the_picker_length() {
    let provider = RecordingProvider::answering(&"a".repeat(60));

    let title = call_llm_for_title(provider, &["ask"]).await.unwrap();

    assert_eq!(title, "a".repeat(40), "a title is cut to the picker length");
    assert!(
        title.chars().count() <= MAX_TITLE_LENGTH,
        "a title never outgrows the row it is shown in"
    );
}

/// protects: the model's own punctuation does not reach the picker — a
/// quoted title is shown unquoted, or the row reads as a quotation.
#[tokio::test]
async fn surrounding_quote_characters_are_stripped_from_the_title() {
    let provider = RecordingProvider::answering("\"Quoted title\"");
    let title = call_llm_for_title(provider, &["ask"]).await.unwrap();
    assert_eq!(title, "Quoted title");

    let provider = RecordingProvider::answering("「Quoted title」");
    let title = call_llm_for_title(provider, &["ask"]).await.unwrap();
    assert_eq!(title, "Quoted title");
}

/// protects: a model that says nothing produces no title — the caller
/// treats an empty title as "nothing to write", not as a blank row in the
/// picker. fails_when: an empty answer becomes a title.
#[tokio::test]
async fn an_empty_model_answer_is_an_empty_title() {
    let provider = RecordingProvider::answering("   ");

    let title = call_llm_for_title(provider, &["ask"]).await.unwrap();

    assert!(title.is_empty(), "an empty answer is an empty title");
}

// ── is_title_generated ─────────────────────────────────────────────────

/// protects: a metadata file that cannot be parsed is treated as "not
/// titled" — a corrupt file must not freeze the title pass forever.
#[test]
fn a_corrupt_session_metadata_is_not_treated_as_titled() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("session_meta.json"), b"{ this is not json").unwrap();

    assert!(
        !is_title_generated(dir.path()),
        "an unreadable metadata file leaves the session untitled"
    );
}
