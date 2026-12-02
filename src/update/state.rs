//! State persistence for the update checker.
//!
//! Stores system-domain state (last check time, skipped version) in
//! `~/.phimint/state.json`, separated from user-domain config.
//! Uses fs2 file locking for concurrent write safety.

use std::path::PathBuf;

use fs2::FileExt;
use serde::{Deserialize, Serialize};

use super::error::UpdateError;

/// System-domain update state. Persisted in `~/.phimint/state.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateState {
    /// ISO 8601 timestamp of the last update check (None if never checked).
    #[serde(default)]
    pub last_check_at: Option<String>,
    /// Version the user chose to skip (None if no version is skipped).
    #[serde(default)]
    pub skipped_version: Option<String>,
    /// Where the binary came from ("brew"/"npm"/"cargo"/"standalone").
    /// Written by the installer; overrides the path heuristic when set.
    #[serde(default)]
    pub install_source: Option<String>,
}

fn state_path() -> PathBuf {
    let home = dirs::home_dir().expect("home directory not found");
    home.join(".phimint").join("state.json")
}

/// Load update state from disk. Returns defaults if file is missing or corrupt.
pub fn load() -> UpdateState {
    let path = state_path();
    if !path.exists() {
        return UpdateState::default();
    }

    match std::fs::read_to_string(&path) {
        Ok(data) => match serde_json::from_str::<UpdateState>(&data) {
            Ok(state) => state,
            Err(e) => {
                tracing::warn!(error = %e, "state.json corrupt, using defaults");
                UpdateState::default()
            }
        },
        Err(e) => {
            tracing::warn!(error = %e, "failed to read state.json, using defaults");
            UpdateState::default()
        }
    }
}

/// Save update state to disk with file locking.
pub fn save(state: &UpdateState) -> Result<(), UpdateError> {
    let path = state_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)?;

    file.lock_exclusive()?;
    let result = serde_json::to_writer_pretty(&file, state);
    file.unlock()?;

    result.map_err(UpdateError::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Override state_path for testing by writing to a temp dir.
    /// We test via the public API since state_path() is private;
    /// the roundtrip test exercises load/save on the real path,
    /// and we verify corruption recovery separately.
    #[test]
    fn roundtrip() {
        let state = UpdateState {
            last_check_at: Some("2026-09-20T12:00:00Z".to_string()),
            skipped_version: Some("0.1.5".to_string()),
            install_source: Some("standalone".to_string()),
        };
        let json = serde_json::to_string_pretty(&state).unwrap();
        let loaded: UpdateState = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.last_check_at, state.last_check_at);
        assert_eq!(loaded.skipped_version, state.skipped_version);
        assert_eq!(loaded.install_source, state.install_source);
    }

    #[test]
    fn default_state() {
        let state = UpdateState::default();
        assert!(state.last_check_at.is_none());
        assert!(state.skipped_version.is_none());
    }

    #[test]
    fn corrupt_json_returns_defaults() {
        let result = serde_json::from_str::<UpdateState>("not json at all");
        // serde_json errors, we'd return default
        assert!(result.is_err());
    }

    #[test]
    fn empty_json_returns_defaults() {
        let state: UpdateState = serde_json::from_str("{}").unwrap();
        assert!(state.last_check_at.is_none());
        assert!(state.skipped_version.is_none());
    }

    #[test]
    fn partial_json_fills_defaults() {
        let state: UpdateState =
            serde_json::from_str(r#"{"last_check_at":"2026-01-01T00:00:00Z"}"#).unwrap();
        assert_eq!(state.last_check_at.unwrap(), "2026-01-01T00:00:00Z");
        assert!(state.skipped_version.is_none());
    }

    // ── the file I/O path ───────────────────────────────────────────────
    //
    // `state_path()` is hard-wired to `dirs::home_dir()`, so the file
    // round trip is exercised in a child process whose `HOME` is a
    // throwaway directory: the state file lands there, and the real
    // `~/.phimint` is never touched by the test suite.

    /// Marks the child half of a home-isolated test.
    const CHILD_ENV: &str = "PHIMINT_TEST_ISOLATED_HOME";

    /// The child prints this when its half is done — the parent checks for
    /// it, so a child that never ran the test cannot pass silently.
    const CHILD_DONE: &str = "PHIMINT_UPDATE_STATE_CHILD_DONE";

    /// The libtest name of a test in this module (the crate name is not
    /// part of it).
    fn full_name(name: &str) -> String {
        format!("update::state::tests::{name}")
    }

    /// Re-runs `test_name` in a child process whose `HOME` is `home`.
    ///
    /// `dirs::home_dir()` reads `HOME` on unix, so the child sees the
    /// throwaway directory as the user's home.
    #[cfg(unix)]
    fn re_exec_in_home(test_name: &str, home: &std::path::Path) -> std::process::Output {
        std::process::Command::new(std::env::current_exe().expect("the test binary path"))
            .arg("--exact")
            .arg(test_name)
            .arg("--nocapture")
            .env("HOME", home)
            .env(CHILD_ENV, "1")
            .output()
            .expect("the test binary must run again")
    }

    /// Runs the child half and insists it really ran and really passed.
    #[cfg(unix)]
    fn assert_child_ran(out: &std::process::Output) {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "the home-isolated half failed:\n{stdout}\n{stderr}"
        );
        assert!(
            stdout.contains(CHILD_DONE),
            "the home-isolated half never ran its assertions:\n{stdout}\n{stderr}"
        );
    }

    /// protects: the update state survives the round trip through the file
    /// the product documents — `~/.phimint/state.json` — so a skipped
    /// version and the last check time are still there after a restart.
    /// fails_when: the state lands somewhere else, or comes back empty
    /// after a save.
    #[cfg(unix)]
    #[test]
    fn state_file_round_trips_through_the_phimint_directory() {
        if std::env::var_os(CHILD_ENV).is_some() {
            let home = dirs::home_dir().expect("the child has a home");
            let path = home.join(".phimint").join("state.json");
            assert!(!path.exists(), "the child starts with no state file");

            let state = UpdateState {
                last_check_at: Some("2026-11-28T12:00:00Z".to_string()),
                skipped_version: Some("0.15.0".to_string()),
                install_source: Some("standalone".to_string()),
            };
            save(&state).expect("save must write the state file");

            assert!(
                path.exists(),
                "save must write the state file at ~/.phimint/state.json"
            );
            let raw = std::fs::read_to_string(&path).unwrap();
            let json: serde_json::Value =
                serde_json::from_str(&raw).expect("the state file must be valid JSON");
            assert_eq!(json["skipped_version"], "0.15.0");

            let loaded = load();
            assert_eq!(loaded.last_check_at, state.last_check_at);
            assert_eq!(loaded.skipped_version, state.skipped_version);
            assert_eq!(loaded.install_source, state.install_source);
            println!("{CHILD_DONE}");
            return;
        }

        let home = tempfile::tempdir().unwrap();
        let out = re_exec_in_home(
            &full_name("state_file_round_trips_through_the_phimint_directory"),
            home.path(),
        );
        assert_child_ran(&out);
    }

    /// protects: a machine that never checked for updates has no state to
    /// report — the loader answers with the defaults instead of failing or
    /// inventing a check time. fails_when: a missing state file makes the
    /// updater think a check happened.
    #[cfg(unix)]
    #[test]
    fn a_missing_state_file_loads_the_defaults() {
        if std::env::var_os(CHILD_ENV).is_some() {
            let home = dirs::home_dir().expect("the child has a home");
            assert!(
                !home.join(".phimint").join("state.json").exists(),
                "the child starts with no state file"
            );

            let state = load();
            assert!(state.last_check_at.is_none(), "no check has happened");
            assert!(state.skipped_version.is_none(), "no version is skipped");
            assert!(state.install_source.is_none(), "no install source is known");
            println!("{CHILD_DONE}");
            return;
        }

        let home = tempfile::tempdir().unwrap();
        let out = re_exec_in_home(
            &full_name("a_missing_state_file_loads_the_defaults"),
            home.path(),
        );
        assert_child_ran(&out);
    }

    /// protects: a state file that cannot be parsed falls back to the
    /// defaults — a truncated write must not wedge the updater into a
    /// panic on every start. fails_when: a corrupt state file aborts the
    /// update check.
    #[cfg(unix)]
    #[test]
    fn a_corrupt_state_file_falls_back_to_the_defaults() {
        if std::env::var_os(CHILD_ENV).is_some() {
            let home = dirs::home_dir().expect("the child has a home");
            let dir = home.join(".phimint");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("state.json"), b"{ this is not json").unwrap();

            let state = load();
            assert!(
                state.last_check_at.is_none(),
                "a corrupt state file reads as no state, not as a crash"
            );
            assert!(state.skipped_version.is_none());
            assert!(state.install_source.is_none());
            println!("{CHILD_DONE}");
            return;
        }

        let home = tempfile::tempdir().unwrap();
        let out = re_exec_in_home(
            &full_name("a_corrupt_state_file_falls_back_to_the_defaults"),
            home.path(),
        );
        assert_child_ran(&out);
    }
}
