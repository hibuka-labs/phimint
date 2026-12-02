//! Tips cache persistence.
//!
//! Stores the last fetched tips in `~/.phimint/tips-cache.json`, mirroring the
//! update checker's `state.json`: fs2 file locking for concurrent write
//! safety, corrupt files fall back to the built-in defaults.

use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use fs2::FileExt;
use serde::{Deserialize, Serialize};

use super::manifest::TipItem;
use crate::update::error::UpdateError;

/// The last successful tips fetch. Persisted in `~/.phimint/tips-cache.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TipsCache {
    /// Timestamp of the last successful fetch; drives the refresh interval.
    pub fetched_at: DateTime<Utc>,
    /// Tips manifest version the items came from (date stamp, equality-only).
    pub version: String,
    /// The items to show.
    pub items: Vec<TipItem>,
}

fn cache_path() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    Some(home.join(".phimint").join("tips-cache.json"))
}

/// Load the tips cache. Returns `None` when the file is missing, the home
/// directory is unknown, or the file is corrupt (logged, treated as absent).
pub fn load() -> Option<TipsCache> {
    let path = cache_path()?;
    if !path.exists() {
        return None;
    }
    match std::fs::read_to_string(&path) {
        Ok(data) => match serde_json::from_str::<TipsCache>(&data) {
            Ok(cache) => Some(cache),
            Err(e) => {
                tracing::warn!(error = %e, "tips-cache.json corrupt, using built-in tips");
                None
            }
        },
        Err(e) => {
            tracing::warn!(error = %e, "failed to read tips-cache.json, using built-in tips");
            None
        }
    }
}

/// Save the tips cache to disk with file locking.
pub fn save(cache: &TipsCache) -> Result<(), UpdateError> {
    let path = cache_path().ok_or_else(|| {
        UpdateError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "home directory not found",
        ))
    })?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)?;

    file.lock_exclusive()?;
    let result = serde_json::to_writer_pretty(&file, cache);
    file.unlock()?;

    result.map_err(UpdateError::from)
}

/// Whether the cache is younger than `interval` (a future `fetched_at` counts
/// as fresh; a stale cache is refetched on the next refresh attempt).
pub fn is_fresh(cache: &TipsCache, interval: Duration) -> bool {
    let age = Utc::now().signed_duration_since(cache.fetched_at);
    let limit = TimeDelta::try_seconds(interval.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(TimeDelta::MAX);
    age < limit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tips::TipItem;

    #[test]
    fn roundtrip() {
        let cache = TipsCache {
            fetched_at: DateTime::parse_from_rfc3339("2026-10-13T08:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            version: "2026-10-13".to_string(),
            items: vec![TipItem::tip("hello")],
        };
        let json = serde_json::to_string_pretty(&cache).unwrap();
        let loaded: TipsCache = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.fetched_at, cache.fetched_at);
        assert_eq!(loaded.version, "2026-10-13");
        assert_eq!(loaded.items, cache.items);
    }

    #[test]
    fn is_fresh_respects_interval() {
        let cache = TipsCache {
            fetched_at: Utc::now() - chrono::Duration::hours(2),
            version: "2026-10-13".to_string(),
            items: vec![TipItem::tip("x")],
        };
        assert!(!is_fresh(&cache, Duration::from_secs(3600)));
        assert!(is_fresh(&cache, Duration::from_secs(86_400)));
    }

    #[test]
    fn future_fetched_at_counts_as_fresh() {
        let cache = TipsCache {
            fetched_at: Utc::now() + chrono::Duration::minutes(5),
            version: "2026-10-13".to_string(),
            items: vec![TipItem::tip("x")],
        };
        assert!(is_fresh(&cache, Duration::from_secs(3600)));
    }

    // ── the file I/O path ───────────────────────────────────────────────
    //
    // `cache_path()` is hard-wired to `dirs::home_dir()`, so the file
    // round trip is exercised in a child process whose `HOME` is a
    // throwaway directory: the cache lands there, and the real
    // `~/.phimint` is never touched by the test suite.

    /// Marks the child half of a home-isolated test.
    const CHILD_ENV: &str = "PHIMINT_TEST_ISOLATED_HOME";

    /// The child prints this when its half is done — the parent checks for
    /// it, so a child that never ran the test cannot pass silently.
    const CHILD_DONE: &str = "PHIMINT_TIPS_CACHE_CHILD_DONE";

    /// The libtest name of a test in this module (the crate name is not
    /// part of it).
    fn full_name(name: &str) -> String {
        format!("tips::cache::tests::{name}")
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

    /// A cache fixture with one tip in it.
    fn sample_cache() -> TipsCache {
        TipsCache {
            fetched_at: DateTime::parse_from_rfc3339("2026-10-13T08:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            version: "2026-10-13".to_string(),
            items: vec![TipItem::tip("hello")],
        }
    }

    /// protects: the tips cache survives the round trip through the file
    /// the product documents — `~/.phimint/tips-cache.json` — so the tips
    /// band still shows the fetched items after a restart. fails_when: the
    /// cache lands somewhere else, or comes back empty after a save.
    #[cfg(unix)]
    #[test]
    fn the_cache_file_round_trips_through_the_phimint_directory() {
        if std::env::var_os(CHILD_ENV).is_some() {
            let home = dirs::home_dir().expect("the child has a home");
            let path = home.join(".phimint").join("tips-cache.json");
            assert!(!path.exists(), "the child starts with no cache file");

            let cache = sample_cache();
            save(&cache).expect("save must write the cache file");

            assert!(
                path.exists(),
                "save must write the cache at ~/.phimint/tips-cache.json"
            );
            let raw = std::fs::read_to_string(&path).unwrap();
            let json: serde_json::Value =
                serde_json::from_str(&raw).expect("the cache file must be valid JSON");
            assert_eq!(json["version"], "2026-10-13");

            let loaded = load().expect("the cache just written must load");
            assert_eq!(loaded.fetched_at, cache.fetched_at);
            assert_eq!(loaded.version, cache.version);
            assert_eq!(loaded.items, cache.items);
            println!("{CHILD_DONE}");
            return;
        }

        let home = tempfile::tempdir().unwrap();
        let out = re_exec_in_home(
            &full_name("the_cache_file_round_trips_through_the_phimint_directory"),
            home.path(),
        );
        assert_child_ran(&out);
    }

    /// protects: a machine that never fetched tips has no cache — the
    /// loader answers with "none" so the client falls back to the built-in
    /// tips instead of showing an empty band. fails_when: a missing cache
    /// file reads as an empty set of tips.
    #[cfg(unix)]
    #[test]
    fn a_missing_cache_file_loads_as_absent() {
        if std::env::var_os(CHILD_ENV).is_some() {
            let home = dirs::home_dir().expect("the child has a home");
            assert!(
                !home.join(".phimint").join("tips-cache.json").exists(),
                "the child starts with no cache file"
            );

            assert!(load().is_none(), "no cache file means no cache");
            println!("{CHILD_DONE}");
            return;
        }

        let home = tempfile::tempdir().unwrap();
        let out = re_exec_in_home(
            &full_name("a_missing_cache_file_loads_as_absent"),
            home.path(),
        );
        assert_child_ran(&out);
    }

    /// protects: a cache file that cannot be parsed falls back to the
    /// built-in tips — a truncated write must not empty the tips band for
    /// the rest of the session. fails_when: a corrupt cache file aborts
    /// the tips refresh.
    #[cfg(unix)]
    #[test]
    fn a_corrupt_cache_file_loads_as_absent() {
        if std::env::var_os(CHILD_ENV).is_some() {
            let home = dirs::home_dir().expect("the child has a home");
            let dir = home.join(".phimint");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("tips-cache.json"), b"{ this is not json").unwrap();

            assert!(
                load().is_none(),
                "a corrupt cache reads as absent, so the built-in tips serve"
            );
            println!("{CHILD_DONE}");
            return;
        }

        let home = tempfile::tempdir().unwrap();
        let out = re_exec_in_home(
            &full_name("a_corrupt_cache_file_loads_as_absent"),
            home.path(),
        );
        assert_child_ran(&out);
    }
}
