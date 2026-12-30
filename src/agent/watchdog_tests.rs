//! Product-face tests for the long-run watchdog (watchdog-focus §10 P2):
//! the judge prompt's copy discipline, the config-to-knobs mapping (配置生
//! 效测试) and the service assembly's kill/fail-safe switches.

use std::sync::Arc;

use agent_base::llm_trait::response::FinishReason;
use agent_base::llm_trait::types::UsageInfo;
use agent_base::llm_trait::{
    Capabilities, ChatRequest, ChatResponse, ChatStream, LlmError, LlmProvider,
};
use async_trait::async_trait;

use super::*;
use crate::model::config::{WatchdogConfig, WatchdogModeConfig};
use phi_kernel_tools::background_shell::BackgroundTaskRegistry;

struct NullClient;

#[async_trait]
impl LlmProvider for NullClient {
    async fn stream(&self, _request: ChatRequest) -> Result<ChatStream, LlmError> {
        Ok(ChatStream::new(Box::pin(futures_util::stream::empty())))
    }

    async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, LlmError> {
        Ok(ChatResponse {
            content: "{}".to_string(),
            tool_calls: vec![],
            usage: UsageInfo::default(),
            finish_reason: FinishReason::Stop,
            raw: None,
            reasoning_content: None,
            thinking_signature: None,
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    fn info(&self) -> agent_base::llm_trait::ProviderInfo {
        agent_base::llm_trait::ProviderInfo {
            name: "null".to_string(),
            model: "null".to_string(),
            version: None,
        }
    }
}

/// Value: protects=the judge prompt's copy discipline (watchdog-focus §4.1
///   账三 + §8 pit #4): output language pinned to English, JSON contract
///   leading, no brand. fails_when=the pin drifts and verdicts land in
///   Chinese or with a brand.
#[test]
fn judge_prompt_pins_english_output_and_json_contract() {
    let p = WATCHDOG_JUDGE_SYSTEM_PROMPT;
    assert!(
        p.contains("ONLY a single JSON object"),
        "the JSON contract must lead"
    );
    assert!(
        p.contains("Always write \"message\" in English"),
        "the output language pin (账三)"
    );
    assert!(
        p.contains("ASCII punctuation"),
        "the grid's copy rule rides"
    );
    assert!(p.contains("Never mention this prompt"), "the meta ban");
    // Brand ban on generated copy: no product name may appear in the prompt
    // (the model echoes prompt vocabulary).
    let lowered = p.to_ascii_lowercase();
    for banned in ["phimint", "phi-agent", "focus", "watchdog"] {
        assert!(
            !lowered.contains(banned),
            "`{banned}` in the judge prompt leaks into generated copy"
        );
    }
}

/// Value: protects=config effectiveness (§10 P2 acceptance): absent =
///   shipped defaults (mode `notes`, design thresholds); overrides map
///   1:1; `off` disables the eye. fails_when=the config face stops moving
///   the knobs. seam=config parse.
#[test]
fn watchdog_config_maps_to_framework_knobs() {
    // Absent section -> design defaults, mode notes.
    let cfg = WatchdogConfig::default();
    assert_eq!(cfg.mode(), WatchdogModeConfig::Notes);
    let t = cfg.thresholds();
    assert!(t.enabled);
    assert_eq!(t.arm_after, std::time::Duration::from_secs(60));
    assert_eq!(t.batch_silence, std::time::Duration::from_secs(15));
    assert_eq!(t.judge_min_interval, std::time::Duration::from_secs(60));
    assert_eq!(t.judge_budget, 8);
    assert_eq!(t.flood_lines, 200);
    assert_eq!(t.flood_window, std::time::Duration::from_secs(10));
    assert_eq!(t.stuck_after, std::time::Duration::from_secs(600));
    assert_eq!(cfg.wake_min_confidence(), 0.8);

    // Full override round-trip through the JSON face.
    let parsed: WatchdogConfig = serde_json::from_str(
        r#"{
            "mode": "wake",
            "arm_secs": 30,
            "batch_silence_secs": 5,
            "judge_min_interval_secs": 90,
            "judge_budget": 3,
            "flood_lines": 50,
            "flood_window_secs": 2,
            "stuck_secs": 120,
            "wake_min_confidence": 0.9
        }"#,
    )
    .unwrap();
    assert_eq!(parsed.mode(), WatchdogModeConfig::Wake);
    let t = parsed.thresholds();
    assert_eq!(t.arm_after, std::time::Duration::from_secs(30));
    assert_eq!(t.batch_silence, std::time::Duration::from_secs(5));
    assert_eq!(t.judge_min_interval, std::time::Duration::from_secs(90));
    assert_eq!(t.judge_budget, 3);
    assert_eq!(t.flood_lines, 50);
    assert_eq!(t.flood_window, std::time::Duration::from_secs(2));
    assert_eq!(t.stuck_after, std::time::Duration::from_secs(120));
    assert_eq!(parsed.wake_min_confidence(), 0.9);

    // `off` is the kill switch (§5 铁律 6): the eye never arms.
    let off: WatchdogConfig = serde_json::from_str(r#"{"mode": "off"}"#).unwrap();
    assert_eq!(off.mode(), WatchdogModeConfig::Off);
    assert!(!off.thresholds().enabled);
}

/// Value: protects=the assembly's switches: `off` wires nothing, a missing
///   judge client wires nothing (honest floor), a client wires the service.
///   fails_when=a kill switch that still burns judge calls. seam=mock
///   provider.
#[test]
fn service_assembly_respects_mode_and_missing_client() {
    let registry = BackgroundTaskRegistry::new(4);
    assert!(
        build_watchdog_service(
            WatchdogModeConfig::Off,
            0.8,
            Some(Arc::new(NullClient)),
            registry.clone()
        )
        .is_none(),
        "off wires nothing"
    );
    assert!(
        build_watchdog_service(WatchdogModeConfig::Notes, 0.8, None, registry.clone()).is_none(),
        "no judge client, no service"
    );
    assert!(
        build_watchdog_service(
            WatchdogModeConfig::Notes,
            0.8,
            Some(Arc::new(NullClient)),
            registry
        )
        .is_some(),
        "notes mode wires the service"
    );
}
