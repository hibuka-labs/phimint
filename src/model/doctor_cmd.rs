//! The provider-doctor command face: `phimint doctor` (CLI — its exit code
//! is a CI gate) and `/doctor` (TUI). The probe engine is
//! `phi_agent::doctor` (llm-unified); this side resolves the product's
//! config into one endpoint target and renders the report.
//!
//! Design: notes/competitor-improve/B-llm-provider.md §3.1.

use anyhow::Result;

use phi_agent::doctor::{
    DoctorOptions, DoctorReport, DoctorTarget, ProbeLevel, RingReport, RingStatus, run,
};
use phi_agent::llm_trait::{FailureClass, LlmConfig};

use crate::model::bootstrap;
use crate::model::config::{self, EndpointTuple, ModelConfig};
use crate::model::store::ModelStore;

/// What to probe: which tier's endpoint, and how deep to spend.
pub struct Probe {
    /// The tier lane to diagnose ("main" / "lite" / "advanced").
    pub tier: String,
    /// Also run the small chat probe (spends a little).
    pub full: bool,
    /// Also run the tool-call smoke (implies [`Self::full`]).
    pub tool_call: bool,
}

impl Probe {
    fn level(&self) -> ProbeLevel {
        if self.full || self.tool_call {
            ProbeLevel::Full
        } else {
            ProbeLevel::Catalog
        }
    }
}

/// Resolve one endpoint tuple into a probe target. A whole-value
/// `${ENV:VAR}` key reference that does not resolve reads as an EMPTY key
/// naming the reference — "api_key is empty (source: ${ENV:VAR})" points at
/// the line to fix, which is the whole point of the offline ring.
fn target_from_tuple(tuple: &EndpointTuple) -> (DoctorTarget, String) {
    let (model, base_url, configured_key, protocol) = tuple;
    let resolved = config::expand_secret(configured_key);
    let (api_key, key_source) = if resolved.starts_with("${ENV:") {
        (String::new(), resolved.clone())
    } else {
        (
            resolved,
            if configured_key.starts_with("${ENV:") {
                configured_key.clone()
            } else {
                "config file".to_string()
            },
        )
    };
    let target = DoctorTarget {
        config: LlmConfig {
            protocol: if protocol.is_empty() {
                None
            } else {
                protocol.parse().ok()
            },
            api_key,
            model: model.clone(),
            base_url: base_url.clone(),
            options: Default::default(),
        },
        key_source,
    };
    (target, configured_key.clone())
}

/// Run the probes against one endpoint tuple. The pure core both command
/// faces share.
async fn diagnose(tuple: &EndpointTuple, probe: &Probe) -> DoctorReport {
    let (target, _configured) = target_from_tuple(tuple);
    let options = DoctorOptions {
        level: probe.level(),
        tool_call: probe.tool_call,
        ..Default::default()
    };
    run(&target, &options).await
}

/// The CLI face (`phimint doctor`). Always returns its report — including
/// the synthetic one for a config that does not parse — plus the verdict the
/// caller maps onto the process exit code (0 = every ring held, 1 = a ring
/// failed: the CI gate).
pub async fn run_cli(
    config_path: Option<&str>,
    api_key_flag: Option<&str>,
    probe: &Probe,
) -> (DoctorReport, bool) {
    let loaded: Result<Option<ModelConfig>, String> = match config_path {
        Some(path) => {
            let path = std::path::PathBuf::from(path);
            ModelConfig::from_file(&path)
                .map(Some)
                .map_err(|e| e.to_string())
        }
        None => ModelConfig::from_default_location().map_err(|e| e.to_string()),
    };
    let mut config = match loaded {
        Ok(Some(config)) => config,
        Ok(None) => {
            return (
                parse_failure_report(config_path, "no config file found (run `phimint init`)"),
                false,
            );
        }
        Err(err) => return (parse_failure_report(config_path, &err), false),
    };

    // The key in force is the boot rule (CLI --api-key > PHIMINT_API_KEY >
    // the file's key) — the same value the app would travel under.
    let env_key = std::env::var("PHIMINT_API_KEY").ok();
    if let Some(key) =
        bootstrap::effective_api_key(api_key_flag, env_key.as_deref(), config.api_key.as_deref())
    {
        config.api_key = Some(key.to_string());
    }

    let Some(tuple) = config.tier_config(&probe.tier) else {
        return (
            parse_failure_report(
                config_path,
                &format!(
                    "unknown tier '{}' (expected main, lite or advanced)",
                    probe.tier
                ),
            ),
            false,
        );
    };
    let report = diagnose(&tuple, probe).await;
    let ok = report.ok();
    (report, ok)
}

/// A one-ring report for a config that never got as far as probing: the
/// offline ring is where "config 解析" belongs.
fn parse_failure_report(config_path: Option<&str>, err: &str) -> DoctorReport {
    DoctorReport {
        target: config_path.unwrap_or("config.json").to_string(),
        rings: vec![RingReport {
            name: "offline",
            status: RingStatus::Fail,
            breakpoint: Some(FailureClass::Config),
            detail: format!("config does not parse: {err}"),
        }],
    }
}

/// The TUI face (`/doctor [full] [tool]`). `None` input shapes answer with
/// the usage line; otherwise the report renders as the reply. Probes the
/// store's CURRENT effective main — the endpoint the session is actually
/// talking to (a `/model` switch is included, unlike a file re-read).
pub async fn handle_slash(
    input: &str,
    model_store: &tokio::sync::Mutex<ModelStore>,
) -> Option<String> {
    let mut probe = Probe {
        tier: "main".to_string(),
        full: false,
        tool_call: false,
    };
    for arg in input.split_whitespace().skip(1) {
        match arg {
            "full" => probe.full = true,
            "tool" => probe.tool_call = true,
            _ => return Some(usage().to_string()),
        }
    }
    let tuple = {
        let store = model_store.lock().await;
        store.tier_tuple(&probe.tier)
    };
    Some(diagnose(&tuple, &probe).await.render())
}

/// `/doctor` usage line (also the CLI help's shape).
pub fn usage() -> &'static str {
    "usage: /doctor [full] [tool]\n  \
     /doctor        config + GET /models (free)\n  \
     /doctor full   + small chat probe (spends a little)\n  \
     /doctor tool   + tool-call smoke"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// protects: the verdict is the CI gate — a failing ring reads as a
    /// non-zero exit, a clean run (notes and skips included) as zero.
    /// fails_when: a note or a skip fails the gate, or a FAIL passes it.
    /// no_claim: the exit codes themselves (main.rs maps the bool).
    #[test]
    fn the_verdict_fails_only_on_a_failed_ring() {
        let clean = DoctorReport {
            target: "t".to_string(),
            rings: vec![
                RingReport {
                    name: "offline",
                    status: RingStatus::Pass,
                    breakpoint: None,
                    detail: String::new(),
                },
                RingReport {
                    name: "catalog",
                    status: RingStatus::Note,
                    breakpoint: None,
                    detail: "not supported".to_string(),
                },
            ],
        };
        assert!(clean.ok());

        let broken = DoctorReport {
            target: "t".to_string(),
            rings: vec![RingReport {
                name: "catalog",
                status: RingStatus::Fail,
                breakpoint: Some(FailureClass::Auth),
                detail: "401".to_string(),
            }],
        };
        assert!(!broken.ok());
    }

    /// protects: an unresolved `${ENV:VAR}` key reads as an EMPTY key naming
    /// the reference — the offline ring points at the variable, not at "the
    /// API".
    /// fails_when: the unresolved reference travels to the wire as if it
    /// were a key, or the report loses the reference name.
    /// no_claim: how the app itself treats a missing env (boot gate).
    #[test]
    fn an_unresolved_env_key_reads_as_empty_naming_the_reference() {
        let tuple: EndpointTuple = (
            "gpt-5.4-mini".to_string(),
            "https://api.openai.com/v1".to_string(),
            "${ENV:MISSING_VAR}".to_string(),
            "openai".to_string(),
        );
        let (target, _) = target_from_tuple(&tuple);
        assert_eq!(target.config.api_key, "");
        assert_eq!(target.key_source, "${ENV:MISSING_VAR}");
    }

    /// protects: the `/doctor` grammar is three shapes and nothing else —
    /// unknown args answer with the usage line instead of half-probing,
    /// while a valid shape returns the rendered report (here against a dead
    /// endpoint: connection refused, named as the breakpoint).
    /// fails_when: a typo'd flag silently runs a probe, or `tool` does not
    /// take the full level with it.
    /// no_claim: the probe results themselves (the engine's fixtures own
    /// those).
    #[tokio::test]
    async fn slash_args_are_free_full_or_tool() {
        let store = tokio::sync::Mutex::new(ModelStore::new(
            test_config(),
            std::sync::Arc::new(NoopProvider),
        ));
        for input in ["/doctor wat", "/doctor full extra"] {
            let answer = handle_slash(input, &store).await.expect("answers");
            assert_eq!(answer, usage().to_string(), "{input}: {answer}");
        }
        let answer = handle_slash("/doctor tool", &store).await.expect("answers");
        assert!(
            answer.contains("breakpoint: connection refused/unreachable"),
            "{answer}"
        );
    }

    // ── breakpoint fixtures through the product face ─────────────────────
    //
    // The engine's fixtures own the FailureClass matrix (llm-unified
    // `tests/doctor_wire.rs`); these own the product face: whatever the
    // engine classifies, `phimint doctor` must NAME the breakpoint in the
    // rendered report and turn a failed ring into the verdict a CI gates on
    // (B-llm-provider.md §3.1: 断 key / 断网 / 错 base_url / 429 各一
    // fixture，分别报对断点). They run through `run_cli` — the face
    // main.rs maps onto the exit code — against real local endpoints.

    /// protects: the 断网 fixture — a refused connection names its
    /// breakpoint ("connection refused/unreachable") and fails the verdict.
    /// fails_when: the break travels to the user unnamed, or a dead
    /// endpoint passes the gate.
    /// no_claim: the engine's transport classification (its own fixtures).
    #[tokio::test]
    async fn a_refused_endpoint_names_the_connect_breakpoint() {
        let dead = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = dead.local_addr().expect("addr");
        drop(dead); // nobody is listening: connection refused
        let config = config_file(&format!(
            r#"{{ "base_url": "http://{addr}/v1", "api_key": "sk-test", "main": "m" }}"#
        ));
        let (report, ok) = run_cli(
            Some(config.path().to_str().expect("utf-8")),
            None,
            &main_probe(),
        )
        .await;
        let text = report.render();
        assert!(!ok, "a refused endpoint must fail the verdict: {text}");
        assert!(
            text.contains("breakpoint: connection refused/unreachable"),
            "{text}"
        );
        let catalog = ring(&report, "catalog");
        assert_eq!(catalog.status, RingStatus::Fail, "{}", catalog.detail);
        assert_eq!(catalog.breakpoint, Some(FailureClass::Connect));
    }

    /// protects: the 429 quota fixture — a rate-limited response names its
    /// breakpoint ("429 rate limited / quota") and fails the verdict.
    /// fails_when: the quota break loses its name, or 429 passes the gate.
    /// no_claim: the engine's status-code matrix (its own fixtures).
    #[tokio::test]
    async fn a_quota_429_names_the_rate_limit_breakpoint() {
        let addr = responding_endpoint(429, "Rate limit exceeded");
        let config = config_file(&format!(
            r#"{{ "base_url": "http://{addr}/v1", "api_key": "sk-test", "main": "m" }}"#
        ));
        let (report, ok) = run_cli(
            Some(config.path().to_str().expect("utf-8")),
            None,
            &main_probe(),
        )
        .await;
        let text = report.render();
        assert!(!ok, "429 must fail the verdict: {text}");
        assert!(
            text.contains("breakpoint: 429 rate limited / quota"),
            "the quota/rate-limit break must be named: {text}"
        );
        let catalog = ring(&report, "catalog");
        assert_eq!(catalog.status, RingStatus::Fail, "{}", catalog.detail);
        assert_eq!(catalog.breakpoint, Some(FailureClass::RateLimited));
    }

    /// protects: the offline stage spends zero network traffic — its checks
    /// are pure, and when they fail the wire is never touched (the catalog
    /// ring is skipped, naming why). Zero accepts on a real listening socket
    /// is the assertion (B-llm-provider.md §3.1: offline 零网络流量).
    /// fails_when: a broken config still probes the network, or the skip
    /// loses its reason.
    /// no_claim: `ProbeLevel::Offline` depth itself (the engine's
    /// offline-level fixture owns that).
    #[tokio::test]
    async fn the_offline_stage_spends_no_network_traffic() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().expect("addr");
        // The offline ring must fail — the key is an unresolved env
        // reference — and that failure must reach no wire at all.
        let tuple: EndpointTuple = (
            "gpt-5.4-mini".to_string(),
            format!("http://{addr}/v1"),
            "${ENV:PHIMINT_TEST_NO_SUCH_KEY}".to_string(),
            "openai".to_string(),
        );
        let report = diagnose(&tuple, &main_probe()).await;
        let offline = ring(&report, "offline");
        assert_eq!(offline.status, RingStatus::Fail, "{}", offline.detail);
        assert!(
            offline.detail.contains("${ENV:PHIMINT_TEST_NO_SUCH_KEY}"),
            "the offline ring must name the dead reference: {}",
            offline.detail
        );
        let catalog = ring(&report, "catalog");
        assert_eq!(
            catalog.status,
            RingStatus::Skipped,
            "a disproved premise skips the wire: {}",
            catalog.detail
        );
        match listener.accept() {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            other => panic!("the offline stage opened a connection: {other:?}"),
        }
    }

    fn main_probe() -> Probe {
        Probe {
            tier: "main".to_string(),
            full: false,
            tool_call: false,
        }
    }

    fn ring<'a>(report: &'a DoctorReport, name: &str) -> &'a RingReport {
        report
            .rings
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("no {name} ring in {:?}", report.rings))
    }

    /// A throwaway config file for `run_cli` — the endpoint is the only
    /// thing that varies between fixtures.
    fn config_file(json: &str) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().expect("temp config");
        std::io::Write::write_all(&mut file, json.as_bytes()).expect("write config");
        file
    }

    /// A provider stand-in that answers every request with `status` and
    /// `body` — the fixtures need a wire response, not a mock framework.
    fn responding_endpoint(status: u16, body: &str) -> std::net::SocketAddr {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let body = body.to_string();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = [0u8; 8192];
                let _ = std::io::Read::read(&mut stream, &mut request);
                let response = format!(
                    "HTTP/1.1 {status} Status\r\n\
                     content-type: text/plain\r\n\
                     content-length: {}\r\n\
                     connection: close\r\n\r\n\
                     {body}",
                    body.len()
                );
                let _ = std::io::Write::write_all(&mut stream, response.as_bytes());
            }
        });
        addr
    }

    fn test_config() -> ModelConfig {
        serde_json::from_str(
            r#"{ "base_url": "http://127.0.0.1:1", "api_key": "sk-test", "main": "m" }"#,
        )
        .expect("config parses")
    }

    struct NoopProvider;

    #[async_trait::async_trait]
    impl phi_agent::llm_trait::LlmProvider for NoopProvider {
        async fn stream(
            &self,
            _request: phi_agent::llm_trait::ChatRequest,
        ) -> Result<phi_agent::llm_trait::ChatStream, phi_agent::llm_trait::LlmError> {
            Err(phi_agent::llm_trait::LlmError::llm("noop"))
        }
        async fn chat(
            &self,
            _request: phi_agent::llm_trait::ChatRequest,
        ) -> Result<phi_agent::llm_trait::ChatResponse, phi_agent::llm_trait::LlmError> {
            Err(phi_agent::llm_trait::LlmError::llm("noop"))
        }
        fn capabilities(&self) -> phi_agent::llm_trait::Capabilities {
            phi_agent::llm_trait::Capabilities::default()
        }
        fn info(&self) -> phi_agent::llm_trait::ProviderInfo {
            phi_agent::llm_trait::ProviderInfo {
                name: "noop".to_string(),
                model: "m".to_string(),
                version: None,
            }
        }
    }
}
