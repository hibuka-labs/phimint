//! Model fallback chain — service-side failures hop to a configured backup.
//!
//! Design: notes/competitor-improve/B-llm-provider.md §3.2. When the model a
//! request is serving dies on the SERVICE side (429 / 5xx / timeout /
//! unreachable), the request is re-sent once per configured backup model; a
//! request error (4xx) never hops — falling back there would re-send the same
//! bad request and mask the bug behind it.
//!
//! Shape of the config (top level, beside the tier definitions — entries are
//! model pointers, the `model` key's syntax):
//!
//! ```json
//! "fallback": {
//!   "main":    ["gpt-5.4", { "model": "claude-sonnet-4", "base_url": "…", "api_key": "${ENV:…}" }],
//!   "advanced": ["o1-preview"]
//! }
//! ```
//!
//! Semantics, deliberately narrow:
//!
//! * **The lane that broke picks the chain.** A request carrying a model
//!   override (a sub-agent lane, a pinned judge) walks THAT model's tier
//!   chain; a plain request walks the wrapper's own tier chain. A model no
//!   tier claims walks nothing — cross-lane degrade is explicit configuration
//!   only (`fallback.advanced` is where an advanced→lite drop must be
//!   written), so an advanced task never lands on a lite model silently.
//! * **Each entry is tried once.** The chain cannot loop; exhaustion ends in
//!   one error naming every model that was tried.
//! * **Not a retry layer.** Transport-level backoff/retry lives below (the
//!   engine's `RetryConfig`); this layer swaps MODELS, once each.
//! * **Accounting is process-global** ([`session_snapshot`] feeds
//!   `SessionMetrics.custom` through the product's `session_custom` seam).
//!   Sub-agents share the parent's provider `Arc`, so a child's degrade hop
//!   lands in the same ledger — the metrics-child-leak class cannot recur.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde::Deserialize;

use phi_agent::llm_trait::{
    Capabilities, ChatRequest, ChatResponse, ChatStream, LlmError, LlmProvider, ProviderInfo,
};

use crate::model::config::{ModelConfig, TierConfig};

/// One link of a fallback chain: the model to switch to and the provider
/// that serves it (already watched like every other provider).
pub struct FallbackEntry {
    pub model: String,
    pub provider: Arc<dyn LlmProvider>,
}

/// A provider that hops a configured chain on service-side failures.
pub struct FallbackProvider {
    /// The tier lane this wrapper serves ("main", "lite", …) — named in
    /// every degrade event.
    tier: String,
    /// The model a model-less request is serving.
    primary_model: String,
    inner: Arc<dyn LlmProvider>,
    /// The chain for this wrapper's own lane (also plain requests).
    default_chain: Vec<FallbackEntry>,
    /// Chains by request model: the lane that broke picks the chain. A model
    /// absent from this map has no chain — see the module docs.
    lanes: HashMap<String, Vec<FallbackEntry>>,
}

/// Wrap a provider with the fallback chain of `tier`. `default_chain` is the
/// chain for model-less requests; `lanes` maps each configured tier's model
/// name to its own chain.
pub fn wrap(
    tier: &str,
    primary_model: &str,
    primary: Arc<dyn LlmProvider>,
    default_chain: Vec<FallbackEntry>,
    lanes: HashMap<String, Vec<FallbackEntry>>,
) -> Arc<dyn LlmProvider> {
    Arc::new(FallbackProvider {
        tier: tier.to_string(),
        primary_model: primary_model.to_string(),
        inner: primary,
        default_chain,
        lanes,
    })
}

impl FallbackProvider {
    /// The chain for one request: the lane that broke, or this tier's own.
    /// An unknown lane (a model no tier claims) has NO chain — cross-lane
    /// degrade is explicit configuration, never a default.
    fn chain_for(&self, request: &ChatRequest) -> Vec<FallbackEntry> {
        match request.model.as_deref() {
            None => clone_entries(&self.default_chain),
            Some(model) if model == self.primary_model => clone_entries(&self.default_chain),
            Some(model) => self
                .lanes
                .get(model)
                .map(|chain| clone_entries(chain))
                .unwrap_or_default(),
        }
    }

    /// Where the request was being served before the walk started.
    fn served_model(&self, request: &ChatRequest) -> String {
        request
            .model
            .clone()
            .unwrap_or_else(|| self.primary_model.clone())
    }
}

fn clone_entries(entries: &[FallbackEntry]) -> Vec<FallbackEntry> {
    entries
        .iter()
        .map(|entry| FallbackEntry {
            model: entry.model.clone(),
            provider: entry.provider.clone(),
        })
        .collect()
}

/// Walk the chain on `chat`. The first attempt is the primary; each hop
/// rewrites the request's model to the entry's. A non-service-side failure
/// anywhere ends the walk immediately and surfaces it as-is.
async fn walk_chat(
    tier: &str,
    chain: &[FallbackEntry],
    mut request: ChatRequest,
    mut last_err: LlmError,
    start_model: &str,
) -> Result<ChatResponse, LlmError> {
    for entry in chain {
        // The model the failing attempt was serving: the request's own
        // override once a hop rewrote it, else the lane's start model.
        let from = request
            .model
            .clone()
            .unwrap_or_else(|| start_model.to_string());
        record(tier, &from, &entry.model, &last_err);
        request.model = Some(entry.model.clone());
        match entry.provider.chat(request.clone()).await {
            Ok(response) => return Ok(response),
            Err(err) if err.failure_class().is_service_side() => last_err = err,
            Err(err) => return Err(err),
        }
    }
    Err(exhausted(start_model, chain, &last_err))
}

/// The same walk for `stream` — only a stream that never STARTS falls back;
/// a stream already being delivered is committed to its endpoint.
async fn walk_stream(
    tier: &str,
    chain: &[FallbackEntry],
    mut request: ChatRequest,
    mut last_err: LlmError,
    start_model: &str,
) -> Result<ChatStream, LlmError> {
    for entry in chain {
        let from = request
            .model
            .clone()
            .unwrap_or_else(|| start_model.to_string());
        record(tier, &from, &entry.model, &last_err);
        request.model = Some(entry.model.clone());
        match entry.provider.stream(request.clone()).await {
            Ok(stream) => return Ok(stream),
            Err(err) if err.failure_class().is_service_side() => last_err = err,
            Err(err) => return Err(err),
        }
    }
    Err(exhausted(start_model, chain, &last_err))
}

/// One error for an exhausted chain: keeps the last failure's shape (so
/// callers still see its status) and names every model that was tried.
fn exhausted(start_model: &str, chain: &[FallbackEntry], last_err: &LlmError) -> LlmError {
    let mut path = vec![start_model.to_string()];
    path.extend(chain.iter().map(|entry| entry.model.clone()));
    let suffix = format!(" [fallback chain exhausted: {}]", path.join(" -> "));
    match last_err {
        LlmError::LlmApi { status, message } => {
            LlmError::api(*status, format!("{message}{suffix}"))
        }
        LlmError::Llm(message) => LlmError::llm(format!("{message}{suffix}")),
        LlmError::Stream(message) => LlmError::stream(format!("{message}{suffix}")),
        LlmError::Config(message) => LlmError::config(format!("{message}{suffix}")),
    }
}

#[async_trait]
impl LlmProvider for FallbackProvider {
    async fn stream(&self, request: ChatRequest) -> Result<ChatStream, LlmError> {
        let chain = self.chain_for(&request);
        let start = self.served_model(&request);
        match self.inner.stream(request.clone()).await {
            Ok(stream) => Ok(stream),
            Err(err) if err.failure_class().is_service_side() && !chain.is_empty() => {
                walk_stream(&self.tier, &chain, request, err, &start).await
            }
            Err(err) => Err(err),
        }
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatResponse, LlmError> {
        let chain = self.chain_for(&request);
        let start = self.served_model(&request);
        match self.inner.chat(request.clone()).await {
            Ok(response) => Ok(response),
            Err(err) if err.failure_class().is_service_side() && !chain.is_empty() => {
                walk_chat(&self.tier, &chain, request, err, &start).await
            }
            Err(err) => Err(err),
        }
    }

    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn info(&self) -> ProviderInfo {
        self.inner.info()
    }
}

// ── degrade ledger ─────────────────────────────────────────────────────

/// One degrade hop. Root and child traffic alike land here: sub-agents ride
/// the parent's provider `Arc`, so there is no per-engine state to leak.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct DegradeEvent {
    /// The tier lane being served ("main", "lite", …).
    pub tier: String,
    pub from_model: String,
    pub to_model: String,
    /// Breakpoint class of the failure that forced the hop (e.g. "RateLimited").
    pub cause_class: String,
    /// The failure text, flattened and truncated.
    pub cause: String,
    /// Unix seconds.
    pub at: u64,
}

static LEDGER: Mutex<Vec<DegradeEvent>> = Mutex::new(Vec::new());

fn record(tier: &str, from: &str, to: &str, err: &LlmError) {
    let event = DegradeEvent {
        tier: tier.to_string(),
        from_model: from.to_string(),
        to_model: to.to_string(),
        cause_class: format!("{:?}", err.failure_class()),
        cause: brief(&err.to_string()),
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };
    if let Ok(mut ledger) = LEDGER.lock() {
        ledger.push(event);
    }
}

/// The session-level metrics view of every degrade hop so far. The product's
/// `session_custom` seam merges this into `SessionMetrics.custom`, which is
/// what lands in `session_metrics.json`.
pub fn session_snapshot() -> serde_json::Value {
    let Ok(events) = LEDGER.lock() else {
        return serde_json::json!({ "fallback": { "degrades": 0, "events": [] } });
    };
    serde_json::json!({
        "fallback": {
            "degrades": events.len(),
            "events": *events,
        }
    })
}

/// First 200 chars, flattened — wire bodies go in records, not dumps.
fn brief(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_ascii_control() { ' ' } else { c })
        .collect();
    let flat = flat.trim();
    if flat.chars().count() > 200 {
        let cut: String = flat.chars().take(200).collect();
        format!("{cut}…")
    } else {
        flat.to_string()
    }
}

/// The lock that serializes the tests touching the global ledger.
#[cfg(test)]
pub(crate) fn ledger_test_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    &LOCK
}

/// Clear the ledger (process-global state outlives one test otherwise).
#[cfg(test)]
pub(crate) fn reset() {
    if let Ok(mut ledger) = LEDGER.lock() {
        ledger.clear();
    }
}

/// The recorded events (test read-back).
#[cfg(test)]
pub(crate) fn events() -> Vec<DegradeEvent> {
    LEDGER
        .lock()
        .map(|ledger| ledger.clone())
        .unwrap_or_default()
}

// ── config: `fallback` table parsing and resolution ────────────────────

/// Lenient parse of the `fallback` chain table. Entries are model pointers
/// (the `model` key's [`TierConfig`] syntax); a malformed entry warns and is
/// dropped instead of failing the whole file — the same contract
/// `model/config`'s `lenient_pointer` keeps for the pointer. An entry's own
/// `fallback` field is not meaningful (chains are depth-1) and is ignored.
pub(crate) fn lenient_fallback<'de, D>(
    deserializer: D,
) -> Result<Option<HashMap<String, Vec<TierConfig>>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    let Some(object) = value.as_object() else {
        tracing::warn!("config `fallback` is not an object; ignoring it");
        return Ok(None);
    };
    let mut table = HashMap::new();
    for (tier, list) in object {
        let Some(entries) = list.as_array() else {
            tracing::warn!("config `fallback.{tier}` is not a list; ignoring it");
            continue;
        };
        let mut chain = Vec::new();
        for entry in entries {
            match serde_json::from_value::<TierConfig>(entry.clone()) {
                Ok(pointer) => chain.push(pointer),
                Err(err) => {
                    tracing::warn!("config `fallback.{tier}` entry is malformed ({err}); dropped")
                }
            }
        }
        table.insert(tier.clone(), chain);
    }
    Ok(Some(table))
}

impl ModelConfig {
    /// The configured fallback chain for one tier, each entry resolved as a
    /// model pointer (own field → top-level default → the configured `main`),
    /// exactly like the `model` selection resolves. Empty when the tier has
    /// no slot — including when only OTHER tiers are configured (cross-tier
    /// degrade is explicit configuration).
    pub fn fallback_chain(&self, tier: &str) -> Vec<crate::model::config::EndpointTuple> {
        let Some(entries) = self.fallback.as_ref().and_then(|slots| slots.get(tier)) else {
            return Vec::new();
        };
        entries
            .iter()
            .map(|entry| self.resolve_with_anchor(entry))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    use phi_agent::llm_trait::{ChatMessage, FailureClass, FinishReason, StreamChunk};

    /// A scripted provider: each call pops the next scripted outcome, and
    /// every call is counted (the walk-once knife reads the count).
    struct Scripted {
        name: String,
        outcomes: Mutex<VecDeque<Result<(), LlmError>>>,
        calls: Mutex<usize>,
    }

    impl Scripted {
        fn new(name: &str, outcomes: Vec<Result<(), LlmError>>) -> Arc<Self> {
            Arc::new(Self {
                name: name.to_string(),
                outcomes: Mutex::new(outcomes.into()),
                calls: Mutex::new(0),
            })
        }

        fn calls(&self) -> usize {
            *self.calls.lock().unwrap()
        }

        fn pop(&self) -> Result<(), LlmError> {
            *self.calls.lock().unwrap() += 1;
            self.outcomes
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| panic!("{}: unscripted call", self.name))
        }
    }

    #[async_trait]
    impl LlmProvider for Scripted {
        async fn stream(&self, _request: ChatRequest) -> Result<ChatStream, LlmError> {
            self.pop()?;
            Ok(ChatStream::new(Box::pin(futures_util::stream::iter(
                Vec::<Result<StreamChunk, LlmError>>::new(),
            ))))
        }
        async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, LlmError> {
            self.pop()?;
            Ok(ChatResponse {
                content: format!("{} ok", self.name),
                reasoning_content: None,
                thinking_signature: None,
                tool_calls: vec![],
                usage: Default::default(),
                finish_reason: FinishReason::Stop,
                raw: None,
            })
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        fn info(&self) -> ProviderInfo {
            ProviderInfo {
                name: self.name.clone(),
                model: self.name.clone(),
                version: None,
            }
        }
    }

    fn entry(model: &str, provider: Arc<Scripted>) -> FallbackEntry {
        FallbackEntry {
            model: model.to_string(),
            provider,
        }
    }

    fn request() -> ChatRequest {
        ChatRequest::new(vec![ChatMessage::user("hi")])
    }

    fn rate_limited() -> LlmError {
        LlmError::api(429, "Rate limit exceeded")
    }

    /// protects: a service-side failure hops the chain, switches the model
    /// and records one degrade event (the session-metrics accounting).
    /// fails_when: the 429 is returned to the caller, the hop keeps the dead
    /// model, or the ledger never hears about it.
    /// no_claim: retry-after pacing (transport retries live below).
    #[tokio::test]
    async fn a_service_side_failure_hops_the_chain_and_records_the_degrade() {
        let _guard = ledger_test_lock().lock().await;
        reset();

        let primary = Scripted::new("model-a", vec![Err(rate_limited())]);
        let backup = Scripted::new("model-b", vec![Ok(())]);
        let wrapped = wrap(
            "main",
            "model-a",
            primary.clone(),
            vec![entry("model-b", backup.clone())],
            HashMap::new(),
        );

        let response = wrapped.chat(request()).await.expect("backup answers");
        assert_eq!(response.content, "model-b ok");

        let events = events();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].tier, "main");
        assert_eq!(events[0].from_model, "model-a");
        assert_eq!(events[0].to_model, "model-b");
        assert_eq!(events[0].cause_class, "RateLimited");
    }

    /// protects: the trigger family is exactly the service-side one — a 429,
    /// a 5xx and a transport timeout each hop AND account, through the same
    /// walk (the acceptance's "429 / 5xx / timeout" triple).
    /// fails_when: any of the three is handed back to the caller instead of
    /// hopping, or a hop goes unrecorded.
    /// no_claim: request-error handling (the negative probe owns it).
    #[tokio::test]
    async fn every_service_side_failure_kind_hops_and_accounts() {
        let _guard = ledger_test_lock().lock().await;
        for err in [
            LlmError::api(429, "Rate limit exceeded"),
            LlmError::api(500, "internal error"),
            LlmError::api(529, "overloaded"),
            LlmError::llm("HTTP request failed: operation timed out"),
        ] {
            reset();
            let primary = Scripted::new("model-a", vec![Err(err.clone())]);
            let backup = Scripted::new("model-b", vec![Ok(())]);
            let wrapped = wrap(
                "main",
                "model-a",
                primary,
                vec![entry("model-b", backup)],
                HashMap::new(),
            );
            wrapped.chat(request()).await.expect("backup answers");
            assert_eq!(events().len(), 1, "for {err}: {:?}", events());
        }
    }

    /// protects: the lane that broke picks the chain — a child-style model
    /// override (sub-agents ride the shared provider) walks ITS tier's
    /// chain and its hop is accounted like any other. This is the
    /// "including sub-agents" half of the accounting contract.
    /// fails_when: an override walks the wrapper's own chain instead, or the
    /// child hop is not recorded.
    /// no_claim: how a child session's OWN metrics file looks (children have
    /// none — the ledger folds into the root session's).
    #[tokio::test]
    async fn a_child_style_model_override_walks_its_own_lanes_chain() {
        let _guard = ledger_test_lock().lock().await;
        reset();

        let primary = Scripted::new("model-a", vec![Err(rate_limited())]);
        let lite_backup = Scripted::new("lite-b", vec![Ok(())]);
        let main_backup = Scripted::new("main-b", vec![Ok(())]);
        let mut lanes = HashMap::new();
        lanes.insert("lite-x".to_string(), vec![entry("lite-b", lite_backup)]);
        lanes.insert("model-a".to_string(), vec![entry("main-b", main_backup)]);
        let wrapped = wrap(
            "main",
            "model-a",
            primary,
            vec![entry("main-b", Scripted::new("main-b", vec![]))],
            lanes,
        );

        let mut req = request();
        req.model = Some("lite-x".to_string());
        let response = wrapped.chat(req).await.expect("lite lane backup answers");
        assert_eq!(response.content, "lite-b ok");

        let events = events();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].from_model, "lite-x");
        assert_eq!(events[0].to_model, "lite-b");
    }

    /// protects: the anti-downgrade knife — a lane with no configured chain
    /// (an advanced model whose tier has no `fallback.advanced`) surfaces
    /// the failure instead of silently borrowing another lane's backup.
    /// fails_when: the request lands on ANY other model, or a degrade event
    /// is recorded for a hop that must not happen.
    /// no_claim: what happens when `fallback.advanced` IS configured (that
    /// is explicit cross-tier degrade and is allowed).
    #[tokio::test]
    async fn an_unconfigured_lane_never_silently_drops_to_another_lanes_model() {
        let _guard = ledger_test_lock().lock().await;
        reset();

        let primary = Scripted::new("model-a", vec![Err(rate_limited())]);
        let main_backup = Scripted::new("main-b", vec![Ok(())]);
        let mut lanes = HashMap::new();
        lanes.insert("model-a".to_string(), vec![entry("main-b", main_backup)]);
        let wrapped = wrap("main", "model-a", primary, vec![], lanes);

        let mut req = request();
        req.model = Some("advanced-x".to_string());
        let err = wrapped.chat(req).await.expect_err("no chain, no answer");
        assert_eq!(err.failure_class(), FailureClass::RateLimited);
        assert!(events().is_empty(), "{:?}", events());
    }

    /// protects: the trigger is narrow — a request error (4xx) never hops,
    /// because the same bad request would fail on every backup and the bug
    /// behind it would go missing.
    /// fails_when: a 400 is retried on the backup or recorded as a degrade.
    /// no_claim: 401/403 handling beyond "do not hop" (auth_watch announces
    /// those).
    #[tokio::test]
    async fn request_errors_do_not_hop() {
        let _guard = ledger_test_lock().lock().await;
        reset();

        let primary = Scripted::new(
            "model-a",
            vec![Err(LlmError::api(400, "bad request: unknown field"))],
        );
        let backup = Scripted::new("model-b", vec![Ok(())]);
        let wrapped = wrap(
            "main",
            "model-a",
            primary.clone(),
            vec![entry("model-b", backup.clone())],
            HashMap::new(),
        );

        let err = wrapped.chat(request()).await.expect_err("400 surfaces");
        assert_eq!(err.failure_class(), FailureClass::BadRequest);
        assert_eq!(backup.calls(), 0, "the backup must not be touched");
        assert!(events().is_empty());
    }

    /// protects: exhaustion is one clear error naming every model tried,
    /// and the chain is walked exactly once each — the no-loop guarantee.
    /// fails_when: any provider is called twice, the error drops the last
    /// failure, or it hides that the chain was tried.
    /// no_claim: which error in the chain is "best" to report (the last one
    /// wins, the ledger keeps the rest).
    #[tokio::test]
    async fn an_exhausted_chain_reports_every_model_and_never_loops() {
        let _guard = ledger_test_lock().lock().await;
        reset();

        let primary = Scripted::new("model-a", vec![Err(rate_limited())]);
        let second = Scripted::new("model-b", vec![Err(rate_limited())]);
        let third = Scripted::new("model-c", vec![Err(LlmError::api(529, "overloaded"))]);
        let wrapped = wrap(
            "main",
            "model-a",
            primary.clone(),
            vec![
                entry("model-b", second.clone()),
                entry("model-c", third.clone()),
            ],
            HashMap::new(),
        );

        let err = wrapped.chat(request()).await.expect_err("chain all dead");
        let text = err.to_string();
        assert!(
            text.contains("fallback chain exhausted: model-a -> model-b -> model-c"),
            "{text}"
        );
        assert!(
            text.contains("overloaded"),
            "the last failure travels: {text}"
        );
        assert_eq!(primary.calls(), 1);
        assert_eq!(second.calls(), 1);
        assert_eq!(third.calls(), 1);
        assert_eq!(events().len(), 2, "one event per hop: {:?}", events());
    }

    /// protects: a non-service-side failure mid-chain stops the walk where
    /// it stands — the request error is the story at that point, not the
    /// outage behind it.
    /// fails_when: the walk continues past a 400 to the next entry.
    /// no_claim: whether the surfaced error is the "right" one to show the
    /// user (it is the freshest).
    #[tokio::test]
    async fn a_request_error_mid_chain_stops_the_walk() {
        let _guard = ledger_test_lock().lock().await;
        reset();

        let primary = Scripted::new("model-a", vec![Err(rate_limited())]);
        let second = Scripted::new(
            "model-b",
            vec![Err(LlmError::api(400, "tools unsupported"))],
        );
        let third = Scripted::new("model-c", vec![Ok(())]);
        let wrapped = wrap(
            "main",
            "model-a",
            primary,
            vec![
                entry("model-b", second.clone()),
                entry("model-c", third.clone()),
            ],
            HashMap::new(),
        );

        let err = wrapped.chat(request()).await.expect_err("stops at the 400");
        assert_eq!(err.failure_class(), FailureClass::BadRequest);
        assert_eq!(third.calls(), 0, "the walk must stop at the 400");
        assert_eq!(events().len(), 1);
    }

    /// protects: the streaming face falls back too — but only when the
    /// stream never started; a delivered stream is committed.
    /// fails_when: a failed stream start is returned to the caller without
    /// trying the backup.
    /// no_claim: mid-stream failures (they belong to the stream already
    /// being delivered).
    #[tokio::test]
    async fn a_failed_stream_start_falls_back() {
        let _guard = ledger_test_lock().lock().await;
        reset();

        let primary = Scripted::new("model-a", vec![Err(rate_limited())]);
        let backup = Scripted::new("model-b", vec![Ok(())]);
        let wrapped = wrap(
            "main",
            "model-a",
            primary,
            vec![entry("model-b", backup)],
            HashMap::new(),
        );

        wrapped
            .stream(request())
            .await
            .expect("backup stream starts");
        assert_eq!(events().len(), 1);
    }

    // ── config parsing ─────────────────────────────────────────────────

    fn config_with(fallback_json: &str) -> ModelConfig {
        let content = format!(
            r#"{{
                "base_url": "https://api.openai.com/v1",
                "api_key": "${{ENV:TOP_KEY}}",
                "main": "gpt-5.4-mini",
                "fallback": {fallback_json}
            }}"#
        );
        serde_json::from_str(&content).expect("config parses")
    }

    /// protects: a malformed `fallback` entry is dropped with a warning and
    /// never bricks the file — the same lenient contract the `model` pointer
    /// keeps. `fallback_chain` resolves entries as pointers: a bare name
    /// rides the top-level endpoint, a tuple carries its own.
    /// fails_when: one bad entry kills the parse, or a bare name stops
    /// inheriting the top-level defaults.
    /// no_claim: nested `fallback` fields inside entries (ignored by design).
    #[test]
    fn fallback_entries_parse_leniently_and_resolve_as_pointers() {
        let config = config_with(
            r#"{ "main": [ "gpt-5.4", 42, { "model": "claude-sonnet-4", "base_url": "https://api.anthropic.com", "api_key": "${ENV:ANTHROPIC_KEY}", "protocol": "anthropic" } ] }"#,
        );
        let chain = config.fallback_chain("main");
        assert_eq!(chain.len(), 2, "{chain:?}");

        // The bare name rides the top-level defaults.
        assert_eq!(chain[0].0, "gpt-5.4");
        assert_eq!(chain[0].1, "https://api.openai.com/v1");
        assert_eq!(chain[0].2, "${ENV:TOP_KEY}");
        // The tuple carries its own endpoint fields (the reference travels,
        // never the secret).
        assert_eq!(chain[1].0, "claude-sonnet-4");
        assert_eq!(chain[1].1, "https://api.anthropic.com");
        assert_eq!(chain[1].2, "${ENV:ANTHROPIC_KEY}");
        assert_eq!(chain[1].3, "anthropic");

        // Other slots stay empty — cross-tier degrade is explicit.
        assert!(config.fallback_chain("advanced").is_empty());
    }

    /// protects: the fallback table is tier-keyed ("the main slot of
    /// fallback"), independent of the `model` selection pointer — a `/model`
    /// switch changes which model is served, never the availability policy.
    /// fails_when: setting the pointer changes `fallback_chain("main")`, or
    /// an unconfigured tier borrows another tier's slot.
    /// no_claim: what the picker shows for fallback (it shows none).
    #[test]
    fn the_chain_is_the_tiers_slot_and_ignores_the_selection_pointer() {
        let mut config = config_with(r#"{ "main": ["gpt-5.4"], "lite": ["gpt-4o-mini"] }"#);
        assert_eq!(config.fallback_chain("main").len(), 1);
        assert_eq!(config.fallback_chain("lite").len(), 1);

        config.model = Some(TierConfig::Simple("gpt-5.4".to_string()));
        assert_eq!(
            config.fallback_chain("main").len(),
            1,
            "pointer must not move the chain"
        );
        assert!(config.fallback_chain("advanced").is_empty());
    }

    /// protects: the metrics view is shaped for `SessionMetrics.custom` and
    /// counts what it lists.
    /// fails_when: the snapshot loses events or reports a count that does
    /// not match the list.
    /// no_claim: the file layout of `session_metrics.json` (phi-telemetry's).
    #[tokio::test]
    async fn the_session_snapshot_counts_what_it_lists() {
        let _guard = ledger_test_lock().lock().await;
        reset();
        record("main", "model-a", "model-b", &rate_limited());

        let snapshot = session_snapshot();
        let fallback = &snapshot["fallback"];
        assert_eq!(fallback["degrades"], 1);
        assert_eq!(fallback["events"][0]["from_model"], "model-a");
        assert_eq!(fallback["events"][0]["to_model"], "model-b");
        assert_eq!(fallback["events"][0]["tier"], "main");
    }
}
