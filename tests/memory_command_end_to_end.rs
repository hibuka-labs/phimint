//! `/memory` end to end through the product command table: the row is listed
//! in the `/` picker, bare `/memory` prints the read-only health line and
//! `/memory gc` runs the explicit apply with manual receipts — all settled as
//! local answers, never a model turn. Isolated temp stores only (the product
//! build's real-HOME 随身 store is never touched here).

use std::path::Path;
use std::sync::Arc;

use phi_agent::llm_trait::{
    Capabilities, ChatRequest, ChatResponse, ChatStream, LlmError, LlmProvider, ProviderInfo,
};
use phi_agent::{MemoryStore, PhiAgent, PhiAgentConfig, Scenario};
use phi_agent_tui::{CommandSpec, ShellFlow};
use tokio::sync::Mutex;

use phimint::model::config::{ModelConfig, TierConfig};
use phimint::model::router::PhimintRouter;
use phimint::model::store::ModelStore;
use phimint::shell::commands::command_table;

struct MockProvider;

#[async_trait::async_trait]
impl LlmProvider for MockProvider {
    async fn stream(&self, _request: ChatRequest) -> Result<ChatStream, LlmError> {
        Err(LlmError::llm(
            "mock provider: local `/memory` commands never call the model",
        ))
    }

    async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, LlmError> {
        Err(LlmError::llm(
            "mock provider: local `/memory` commands never call the model",
        ))
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            name: "mock".to_string(),
            model: "mock-model".to_string(),
            version: None,
        }
    }
}

struct Harness {
    agent: Arc<PhiAgent>,
    model_store: Arc<Mutex<ModelStore>>,
    router: Arc<PhimintRouter>,
    scenario: Arc<Scenario>,
    base: tempfile::TempDir,
}

async fn harness() -> Harness {
    let base = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(MockProvider);
    // A bare agent is enough for command_table's `/memory` path (the model
    // family's engine hot-swap is not exercised here), and it avoids the
    // product build's real-HOME memory startup read.
    let agent = PhiAgent::build(
        PhiAgent::builder(provider.clone(), "memory command e2e".to_string()),
        PhiAgentConfig::default(),
    )
    .expect("bare agent builds");

    let model_store = Arc::new(Mutex::new(ModelStore::new(
        ModelConfig {
            base_url: Some("https://api.example.com/v1".to_string()),
            api_key: Some("sk-test".to_string()),
            protocol: Some("openai".to_string()),
            main: TierConfig::Simple("mock-model".to_string()),
            lite: None,
            advanced: None,
            model: None,
            scene_tiers: None,
            fallback: None,
            update: Default::default(),
            ui: Default::default(),
            code_exec: Default::default(),
            agent: Default::default(),
            watchdog: Default::default(),
        },
        provider as Arc<dyn LlmProvider>,
    )));

    let ws = Arc::new(MemoryStore::new(base.path().join("ws"), "MEMORY.md"));
    let user = Arc::new(MemoryStore::new(base.path().join("user"), "MEMORY.md"));
    let scenario = Arc::new(Scenario {
        workspace: ws,
        user: Some(user),
        others: vec![],
    });

    Harness {
        agent: Arc::new(agent),
        model_store,
        router: Arc::new(PhimintRouter::new()),
        scenario,
        base,
    }
}

fn memory_spec(h: &Harness) -> CommandSpec {
    let (gate, _policy, _rx, _mode) = phimint::approval::build_live_approval("auto", None);
    let external = Arc::new(Mutex::new(phimint::external::state::ExternalState::load(
        h.base.path(),
        h.base.path(),
        gate,
    )));
    command_table(
        Arc::clone(&h.agent),
        Arc::clone(&h.model_store),
        Arc::clone(&h.router),
        external,
        None,
        phimint::agent::trigger::FaceState::detached(),
        phimint::shell::wire::SessionPointer::default(),
        Arc::clone(&h.scenario),
    )
    .into_iter()
    .find(|spec| spec.name == "memory")
    .expect("memory row in the command table")
}

async fn run(spec: &CommandSpec, input: &str) -> String {
    match (spec.action)(input.to_string()).await {
        ShellFlow::Answer(text) => text,
        ShellFlow::AnswerMarkdown(text) => text,
        ShellFlow::AnswerAndRecord { display, .. } => display,
        ShellFlow::Unhandled => panic!("{input} must be answered locally by the memory face"),
    }
}

fn write_rowless(root: &Path, name: &str) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(
        root.join(format!("{name}.md")),
        format!("---\nname: {name}\ndescription: d\nmetadata:\n  type: project\n---\n\nbody\n"),
    )
    .unwrap();
}

/// protects: `/memory` is registered in the command table (picker-visible,
/// help row) and bare `/memory` settles locally with the per-store health line
/// (truth-projection bytes, singular/plural entries, threshold state); unknown
/// subcommands answer with usage. fails_when=the row is missing/typed-only,
/// the input falls through as a model turn, or the health line loses a store.
/// no_claim=wording details beyond the numbers/state (memory_command's unit
/// cards pin those).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn memory_row_is_in_picker_and_bare_memory_prints_health_line() {
    let h = harness().await;
    h.scenario
        .workspace
        .write_memory("alpha", "first", "project", "b", None)
        .unwrap();
    h.scenario
        .workspace
        .write_memory("beta", "second", "project", "b", None)
        .unwrap();
    h.scenario
        .user
        .as_ref()
        .unwrap()
        .write_memory("rule", "user rule", "user", "b", None)
        .unwrap();

    let spec = memory_spec(&h);
    assert!(spec.in_picker, "memory must be listed in the / picker");
    assert!(!spec.help.is_empty(), "memory keeps its help row");

    let text = run(&spec, "/memory").await;
    let ws_bytes = h.scenario.workspace.render_index().unwrap().len();
    let user_bytes = h
        .scenario
        .user
        .as_ref()
        .unwrap()
        .render_index()
        .unwrap()
        .len();
    assert!(
        text.contains(&format!(
            "memory health — this: {ws_bytes}B / 10240B limit, 2 entries, under threshold (80% of 10240B)"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "memory health — user: {user_bytes}B / 10240B limit, 1 entry, under threshold (80% of 10240B)"
        )),
        "{text}"
    );
    assert!(
        text.contains(
            "under threshold (80% of 10240B); gc_runs=0 write_rejected=0 search_hits=0 demoted=0 revived=0"
        ),
        "health lines carry the §11 counter tail: {text}"
    );

    let usage = run(&spec, "/memory bogus").await;
    assert!(usage.contains("usage: /memory [gc]"), "{usage}");
}

/// protects: `/memory gc` through the dispatch closure runs the explicit apply
/// on both stores and prints manual receipts (`已整理`, never `已自动整理`),
/// with disk changes matching the receipts. fails_when=only one store runs,
/// the manual wording claims an automatic run, or the orphan is not archived.
/// no_claim=the framework receipt wording beyond the manual verb.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn memory_gc_runs_explicit_apply_through_dispatch() {
    let h = harness().await;
    let ws_root = h.scenario.workspace.memory_root().to_path_buf();
    let user_root = h
        .scenario
        .user
        .as_ref()
        .unwrap()
        .memory_root()
        .to_path_buf();
    h.scenario
        .workspace
        .write_memory("keeper", "d", "project", "b", None)
        .unwrap();
    write_rowless(&ws_root, "orphan");
    write_rowless(&user_root, "user-orphan");

    let spec = memory_spec(&h);
    let text = run(&spec, "/memory gc").await;
    assert!(text.contains("this: memory: 已整理 — "), "{text}");
    assert!(text.contains("user: memory: 已整理 — "), "{text}");
    assert!(text.contains("收 1 个孤儿"), "{text}");
    assert!(
        !text.contains("已自动整理"),
        "manual /memory gc must not claim an automatic run: {text}"
    );

    assert!(
        !ws_root.join("orphan.md").exists(),
        "workspace orphan archived"
    );
    assert!(ws_root.join(".snapshots").exists(), "snapshot taken");
    assert!(
        !user_root.join("user-orphan.md").exists(),
        "user orphan archived"
    );
    assert!(user_root.join(".snapshots").exists());

    // The manual gc runs on both stores count in the health tail.
    let health = run(&spec, "/memory").await;
    assert!(health.contains("gc_runs=1"), "{health}");
}
