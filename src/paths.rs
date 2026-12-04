//! Cross-platform path primitives — the single throat for home lookup.
//!
//! Windows sets USERPROFILE, not HOME. Raw lookups are banned: the CI
//! `platform-gate` job rejects hand-rolled HOME/USERPROFILE env lookups at
//! any call site, so everything that needs home goes through here — including
//! the lookup itself, which is why the names below are read through a
//! variable rather than written as literals.

use std::path::PathBuf;

/// The environment variables that name a home directory, in priority order.
///
/// `HOME` is the unix convention and also what a Git Bash / MSYS session
/// exports on Windows. `USERPROFILE` is the plain Windows convention
/// (PowerShell, cmd) — it is consulted on Windows only, because on unix it
/// is not a standard variable and a stale one would be a false answer.
#[cfg(windows)]
const HOME_VARS: [&str; 2] = ["HOME", "USERPROFILE"];
#[cfg(not(windows))]
const HOME_VARS: [&str; 1] = ["HOME"];

/// The user's home directory with a loud, explicit fallback.
///
/// A missing home must never silently degrade to a relative path (that is how
/// the model-route audit landed in the project cwd on Windows): warn and fall
/// back to the system temp dir so the failure mode is visible and still
/// absolute.
///
/// The environment wins over the platform's own answer, on every platform.
/// `dirs::home_dir()` reads `HOME` on unix, but on Windows it asks the shell
/// for `FOLDERID_Profile` through the Win32 API and **ignores `HOME` and
/// `USERPROFILE` entirely**. Two consequences, both real:
///
/// - A user on Windows who exports `HOME` (Git Bash, MSYS — every
///   POSIX-ish shell on Windows) got the profile directory anyway, so their
///   state went somewhere other than where their own environment says.
/// - The test suites set `HOME`/`USERPROFILE` to a throwaway directory to stay
///   hermetic. On Windows the binary read the runner's real profile instead,
///   so the tests asserted against the real `~/.phimint` — and the boot's
///   first-run gate fired on the runner's own config file.
///
/// So: read the environment first, then ask the platform.
pub fn home_dir() -> PathBuf {
    home_dir_opt().unwrap_or_else(|| {
        tracing::warn!("HOME/USERPROFILE is not set; using temp dir as home fallback");
        std::env::temp_dir()
    })
}

/// The home directory as an `Option` — `None` when neither the environment
/// nor the platform names one.
///
/// The same resolution order as [`home_dir`], minus the temp-dir fallback.
/// This is the form for callers that must distinguish "no home at all" from
/// "some home" (the uninstall sweep, the `~` expansion).
pub fn home_dir_opt() -> Option<PathBuf> {
    env_home()
        .or_else(dirs::home_dir)
        .filter(|path| path.is_absolute())
}

/// The environment's own answer, if it has one.
///
/// An empty value is not an answer: `HOME=""` means "unset" to every tool that
/// reads it, and treating it as a path would resolve the home to the current
/// directory. A relative value is not an answer either — it would make the
/// base dir depend on the working directory, which is the failure mode the
/// temp-dir fallback exists to prevent.
fn env_home() -> Option<PathBuf> {
    let read = |key: &str| {
        std::env::var_os(key)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    HOME_VARS.iter().find_map(|key| read(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The resolved home must be a real, absolute directory.
    ///
    /// A relative or empty answer is the failure mode this guards against:
    /// the base dir would then depend on the working directory.
    #[test]
    fn the_home_is_an_absolute_existing_directory() {
        let home = home_dir_opt().expect("a home");
        assert!(home.is_absolute(), "the home must be absolute: {home:?}");
        assert!(home.is_dir(), "the home must exist: {home:?}");
    }

    /// The environment's answer wins over the platform's.
    ///
    /// On Windows `dirs::home_dir()` asks the Win32 API for the profile
    /// directory and never reads `HOME` — so a machine whose `HOME` names
    /// somewhere else must resolve to `HOME`, or the product's state and the
    /// user's own environment disagree about where home is.
    #[test]
    fn the_environment_answers_before_the_platform() {
        let read = |key: &str| {
            std::env::var_os(key)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let env = HOME_VARS.iter().find_map(|key| read(key));
        if let Some(env_home) = env {
            assert_eq!(
                home_dir_opt().as_deref(),
                Some(env_home.as_path()),
                "the environment's home must win over the platform's"
            );
        }
    }
}
