//! Tests for the binary's own helpers.
//!
//! Split out of `main.rs` under the 1000-line ceiling.

use super::*;

/// The diagnostics file is base-level (next to `approvals.json`) and
/// named after the variable the transport reads — the two are a pair,
/// so they travel together.
#[test]
fn provider_log_path_pairs_with_the_env_var_name() {
    assert_eq!(
        provider_log_path(Path::new("/tmp/phimint-base")),
        PathBuf::from("/tmp/phimint-base/provider.log")
    );
    assert_eq!(PROVIDER_LOG_ENV, "MAI_UI_PROVIDER_LOG");
}

/// The wiring the fix rests on: the transport's diagnostics need a file
/// named, and the name has to be the one the transport reads.
#[test]
fn installing_the_provider_log_names_the_file_for_the_transport() {
    let dir = tempfile::tempdir().unwrap();
    let path = install_provider_log(dir.path());
    assert_eq!(path, dir.path().join("provider.log"));
    assert_eq!(
        std::env::var(PROVIDER_LOG_ENV).unwrap(),
        path.to_str().unwrap()
    );
}
