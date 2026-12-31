//! The shell's fn slots, assembled product-side (T7c).
//!
//! Each slot is a closure the shell schedules or displays: the update check,
//! the tips fetch, the runtime notices, the session I/O, the session title,
//! the consent and vision probes, and the boot notices. The wording and the
//! policy live here; the shell owns only the mechanism.
//!
//! Split out of [`crate::shell::wire`] so that file stays about the wire
//! itself — the per-session canvas kit and the closures the shell calls.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use phi_agent::ChatMessage;
use phi_agent_tui::{
    ConsentProbe, NoticeProbe, SessionIo, SessionRow, TipsFetchFn, TipsSlot, TitleGenerator,
    TitleSlot, UpdateCheckFn, UpdateSlot, VisionProbe,
};
use tokio::sync::Mutex as AsyncMutex;

use crate::model::store::ModelStore;
use crate::shell::canvas_host;

// ── Update slot ─────────────────────────────────────────────────────────

/// The update seam: one check closure carrying the wording (the shell only
/// schedules and displays). `None` from the closure is silence — including on
/// the manual `/upgrade` path ("already up to date" was always silent).
pub fn update_slot(
    config: crate::model::config::UpdateConfig,
    version: &str,
    auto_check: bool,
) -> UpdateSlot {
    let endpoints = config.endpoints.clone();
    let ver = version.to_string();
    let check: UpdateCheckFn = Arc::new(move || {
        let endpoints = endpoints.clone();
        let ver = ver.clone();
        Box::pin(async move {
            // Single attempt; the endpoints race each other, so an
            // unreachable mirror costs one timeout in parallel rather than
            // one per endpoint in series.
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .connect_timeout(Duration::from_secs(2))
                .build()
                .unwrap_or_default();
            let state = crate::update::state::load();
            match crate::update::checker::check(&client, &endpoints, &state, &ver).await {
                Ok(Some(crate::update::checker::CheckResult::UpgradeAvailable {
                    version, ..
                })) => {
                    // Channel-aware: brew/npm/cargo own their upgrades,
                    // standalone self-replaces via `phimint update` (see
                    // update::install_source).
                    let cmd = crate::update::install_source::detect().upgrade_command();
                    Some(format!("⬆ phimint {version} available - run: {cmd}"))
                }
                Ok(Some(crate::update::checker::CheckResult::UpToDate)) | Ok(None) => None,
                Err(e) => {
                    tracing::debug!(error = %e, "update check failed (silent)");
                    None
                }
            }
        })
    });
    UpdateSlot {
        check,
        auto_check,
        help: "Check for phimint updates".to_string(),
    }
}

// ── Tips slot ───────────────────────────────────────────────────────────

/// The tips seam: built-in defaults (or the cache) render at startup; the
/// fetch closure swaps in cloud content only when the manifest version
/// changed. Never blocks boot: a fresh cache makes the pass a no-op.
pub fn tips_slot(config: &crate::model::config::TipsConfig) -> TipsSlot {
    let endpoints = config.endpoints.clone();
    let interval = Duration::from_secs(config.refresh_interval_secs);
    let fetch: TipsFetchFn = Arc::new(move || {
        let endpoints = endpoints.clone();
        Box::pin(async move {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap_or_default();
            crate::tips::refresh(&client, &endpoints, interval).await
        })
    });
    TipsSlot {
        initial: crate::tips::initial_items(),
        fetch,
    }
}

// ── Notice probe ────────────────────────────────────────────────────────

/// Runtime announcements whose wording and de-dup policy are product-owned:
/// window rotations (with the count since the last announcement) and the
/// futility brake (once per process). The shell pushes each returned line;
/// the probe keeps its own "already announced" state.
pub fn notice_probe() -> NoticeProbe {
    struct Probe {
        last_reset: usize,
        brake_announced: bool,
    }
    let state = Mutex::new(Probe {
        last_reset: 0,
        brake_announced: false,
    });
    Arc::new(move || {
        let mut out = Vec::new();
        let mut probe = state.lock().unwrap();
        let current = crate::shell::context_rotation::window_reset_count();
        if current > probe.last_reset {
            let n = current - probe.last_reset;
            out.push(format!(
                "~ Context window rotated (x{n}) - previous history archived"
            ));
            probe.last_reset = current;
        }
        if !probe.brake_announced && crate::shell::context_rotation::futility_braked() {
            probe.brake_announced = true;
            out.push(
                "! Futility brake: work budget too small - window rotation paused. \
                 Restart with a larger --token-budget."
                    .to_string(),
            );
        }
        // An endpoint that rejected the request (401/403) gets one system
        // line naming the config file, the masked key and the endpoint — the
        // user fixes the config without leaving the transcript.
        if let Some(notice) = crate::model::auth_watch::take_notice() {
            out.push(notice);
        }
        out
    })
}

// ── Session I/O ─────────────────────────────────────────────────────────

/// The resume seam: which sessions exist (with the picker's default-view
/// verdict precomputed into each row), what a rotated session's archived
/// history holds, and how a switch heals `messages.jsonl`.
pub fn session_io() -> SessionIo {
    SessionIo {
        enumerate: Arc::new(|base_dir: &Path, current: Option<&str>| {
            let workspace = crate::session::scope::current_workspace();
            phi_agent::list_sessions(base_dir, current)
                .into_iter()
                .map(|entry| {
                    let in_workspace =
                        crate::session::scope::in_default_scope(&entry, workspace.as_deref());
                    SessionRow {
                        session_dir: entry.session_dir,
                        title: entry.title,
                        last_active_at: entry.last_active_at,
                        in_workspace,
                    }
                })
                .collect()
        }),
        archived: Arc::new(|base_dir: &Path, session_id: &str| {
            crate::session::history::load_archived_messages(base_dir, session_id)
        }),
        restore: Arc::new(|base_dir: &Path, session_id: &str, session_dir: &Path| {
            crate::session::history::restore_messages_jsonl(base_dir, session_id, session_dir)
        }),
        resume_help: "Switch to another session".to_string(),
    }
}

// ── Session-title generation ────────────────────────────────────────────

/// The title seam (T5d): the shell owns the trigger (the 10th user turn, and
/// the pending marker on exit); provider choice and wording are product
/// strategy behind the closures.
pub fn title_slot(model_store: Arc<tokio::sync::Mutex<ModelStore>>) -> TitleSlot {
    let store = Arc::clone(&model_store);
    let generate: TitleGenerator = Arc::new(move |msgs: Vec<ChatMessage>, dir: PathBuf| {
        let model_store = Arc::clone(&store);
        Box::pin(async move {
            let provider = {
                let mut store = model_store.lock().await;
                store.get_or_create_provider("lite").ok()
            };
            if let Some(p) = provider
                && let Err(e) = crate::model::title::generate_session_title(p, &msgs, &dir).await
            {
                tracing::warn!(error = %e, "failed to generate session title");
            }
        })
    });
    let write_marker = Arc::new(|sessions_dir: &Path, session_dir: &Path| {
        crate::model::title::write_pending_title_marker(sessions_dir, session_dir);
    });
    TitleSlot {
        generate,
        write_marker,
    }
}

// ── Consent classification ──────────────────────────────────────────────

/// Which approval prompts are canvas-launch consents (the two-key legend)
/// rather than tool approvals (the three-key tool face). Classification is
/// product policy ([`canvas_host::is_canvas_consent`]).
pub fn consent_probe() -> ConsentProbe {
    Arc::new(canvas_host::is_canvas_consent)
}

/// Vision capability of the live main model (the paste pipeline's gate): the
/// model registry's fact for the current endpoint — `None` for a model the
/// registry has never heard of (never guessed from the fallback profile),
/// when the store lock is momentarily held, or mid-swap while the engine
/// serves a different model than the tier table names (no registry fact
/// belongs to it; the paste then rides and the engine's image budget judges
/// it).
pub fn vision_probe(model_store: Arc<AsyncMutex<ModelStore>>) -> VisionProbe {
    Arc::new(move || {
        let store = model_store.try_lock().ok()?;
        // Mid-swap (a staged engine swap still pending): the tier table
        // already names the pick while the old model still serves — step
        // aside rather than answer for the wrong model.
        if let Some(serving) = store.serving_model()
            && serving != store.tier_tuple("main").0
        {
            return None;
        }
        let (model, base_url, _api_key, protocol) = store.tier_tuple("main");
        // The shared registry: the probe runs per paste, and `builtin()`
        // rebuilds the tables on every call for nothing.
        let registry = phi_agent::ModelRegistry::shared();
        let profile = registry.lookup_known(
            model.as_str(),
            Some(base_url.as_str()),
            protocol.parse::<phi_agent::llm_trait::Protocol>().ok(),
        )?;
        Some(profile.capabilities.supports_vision)
    })
}

// ── Boot notices ────────────────────────────────────────────────────────

/// Quiet boot hint naming the main model in force and this session's id on
/// one line. The id answers "which session am I in" and stands in for the
/// log path — it is the directory name under `~/.phimint/sessions/`, so the
/// logs stay findable without printing their path on every boot.
pub fn boot_hint(model: &str, session_id: &str) -> String {
    format!("main model: {model} - session id: {session_id}")
}

/// The boot hint for a RESUMED session: same quiet grey chrome, but the
/// resume marker names the session id outright — "which session am I in" is
/// the first question a resume raises. No log tail: the id already names
/// where the logs live, and printing it twice would just add noise.
pub fn resume_hint(session_id: &str, model: &str) -> String {
    format!("↩ resumed session {session_id} - main model: {model}")
}

/// One-shot startup notices, aggregated product-side before `run()` (the
/// shell prints each as `! {notice}` on the first frame): the token-budget
/// clamp, the socket-board load errors, and the code road degrade. A session
/// switch never replays them.
pub fn startup_notices(socket_notices: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(notice) = crate::shell::context_rotation::take_clamp_notice() {
        out.push(notice);
    }
    out.extend(socket_notices);
    if let Some(notice) = crate::shell::file_face::take_startup_notice() {
        out.push(notice);
    }
    out
}
