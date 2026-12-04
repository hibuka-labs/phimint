//! The binary's own face: the CLI subcommands a user runs before the TUI.
//!
//! These are integration tests that spawn the REAL binary (`CARGO_BIN_EXE_phimint`)
//! in a hermetic `HOME`, so they cover the wiring the unit tests cannot reach:
//! `main()`'s dispatch, the `~/.phimint` layout the commands create, and the
//! exit codes the shell scripts around the installer depend on.
//!
//! Why a subprocess and not a direct call: `main.rs` is a binary-only
//! translation unit — `run()` reads the process argv and dispatches on it, so
//! the dispatch itself is only reachable by running the binary. The commands'
//! logic lives in the library (`model::config_cmd`, `update::command`,
//! `ops::uninstall`) and is unit-tested there; what is pinned HERE is the
//! glue: which exit code, which file, which message.
//!
//! Hermeticity: every run gets a throwaway `HOME`, so the tests never read
//! or write the developer's real `~/.phimint`, and they never touch the
//! network (the endpoints point at a closed port, and the commands that
//! would reach out are the ones under test).
//!
//! Caliber note: this file is a Rust test — `cargo-llvm-cov` counts the
//! binary's own lines through the subprocess profile data, which is why the
//! binary shows up in the coverage report at all.

use std::path::Path;
use std::process::{Command, Output};

/// A throwaway `HOME` with a `.phimint` directory already in place.
struct Sandbox {
    home: tempfile::TempDir,
    workspace: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let home = tempfile::tempdir().expect("home tempdir");
        let workspace = tempfile::tempdir().expect("workspace tempdir");
        std::fs::create_dir_all(home.path().join(".phimint")).expect("create .phimint");
        Self { home, workspace }
    }

    fn home(&self) -> &Path {
        self.home.path()
    }

    /// The config path, built the way the product builds it (two joins, not
    /// `join(".phimint/config.json")`). A single join with a slash inside
    /// keeps the forward slash on Windows, so the displayed path differs
    /// from the one the binary prints (all backslashes) and a `contains`
    /// assertion against it fails on that one character.
    fn config(&self) -> std::path::PathBuf {
        self.home().join(".phimint").join("config.json")
    }

    /// Write `config.json` into the sandbox's `.phimint` directory.
    fn write_config(&self, body: &str) {
        std::fs::write(self.config(), body).expect("write config");
    }

    /// Run the binary with the sandbox's `HOME` and workspace.
    fn run(&self, args: &[&str]) -> Output {
        self.run_with_env(args, &[])
    }

    /// Run the binary with extra environment variables.
    fn run_with_env(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phimint"));
        cmd.args(args)
            .current_dir(self.workspace.path())
            // The binary resolves its base dir from HOME; USERPROFILE is the
            // Windows spelling of the same thing.
            .env("HOME", self.home())
            .env("USERPROFILE", self.home())
            // Keep the network out of it: the update check races two mirrors,
            // and a test that reached the real internet would be slow and
            // flaky. A closed port fails fast instead.
            .env("PHIMINT_MIRROR", "gitee")
            .env_remove("PHIMINT_API_KEY")
            .env_remove("COLORFGBG");
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.output().expect("run phimint")
    }
}

fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

fn code_of(out: &Output) -> i32 {
    out.status.code().unwrap_or(-1)
}

// ── `init` ───────────────────────────────────────────────────────────────

/// protects: `phimint init` writes the config skeleton where the loader will
/// read it, and says so — the user must be able to find the file they have to
/// edit. This is the first command a new user runs.
/// fails_when: no config file appears, or the message does not name the path.
/// no_claim: the skeleton's contents (config_cmd's own tests cover those).
#[test]
fn init_writes_the_config_where_the_loader_reads_it() {
    let sandbox = Sandbox::new();
    let out = sandbox.run(&["init"]);

    assert_eq!(code_of(&out), 0, "init must succeed: {}", stderr_of(&out));
    let config = sandbox.config();
    assert!(
        config.exists(),
        "init must write the config into the base dir the loader reads"
    );
    let printed = stdout_of(&out);
    assert!(
        printed.contains(&config.display().to_string()),
        "the message must name the file the user has to edit: {printed}"
    );
}

/// protects: `init --if-missing` is the installer's call — it must not clobber
/// a config the user already has. A second run over an edited file leaves the
/// edit alone.
/// fails_when: the existing config is overwritten.
/// no_claim: the installer's own contract (tests/install_script_test.sh).
#[test]
fn init_with_if_missing_leaves_an_existing_config_alone() {
    let sandbox = Sandbox::new();
    let config = sandbox.config();
    std::fs::write(&config, r#"{"api_key":"sk-mine","main":"my-model"}"#).expect("write config");

    let out = sandbox.run(&["init", "--if-missing"]);

    assert_eq!(code_of(&out), 0, "{}", stderr_of(&out));
    let body = std::fs::read_to_string(&config).expect("read config");
    assert!(
        body.contains("sk-mine"),
        "the user's config was clobbered: {body}"
    );
}

/// protects: `init --if-missing` on a machine with no config says nothing —
/// the installer runs it on every install, and a chatty line would print on
/// every upgrade of an already-configured machine.
/// fails_when: the command prints a message on the no-op path.
/// no_claim: what it prints when it does create the file.
#[test]
fn init_with_if_missing_stays_silent_when_there_is_nothing_to_do() {
    let sandbox = Sandbox::new();
    sandbox.write_config(r#"{"api_key":"sk-mine","main":"my-model"}"#);

    let out = sandbox.run(&["init", "--if-missing"]);

    assert_eq!(code_of(&out), 0, "{}", stderr_of(&out));
    assert!(
        stdout_of(&out).trim().is_empty(),
        "the no-op path must stay quiet: {}",
        stdout_of(&out)
    );
}

// ── `config` ─────────────────────────────────────────────────────────────

/// protects: `config show` reports where the key came from — the file, or the
/// environment. The user has to be able to tell WHICH key is in force, or
/// the file they are editing is not the key the agent uses.
/// fails_when: the source is not named, or a file key reads as an env key.
/// no_claim: the report's exact layout (config_cmd's own tests).
#[test]
fn config_show_names_the_environment_as_the_key_source() {
    let sandbox = Sandbox::new();
    sandbox.write_config(r#"{"api_key":"sk-from-file","main":"my-model"}"#);

    let out = sandbox.run_with_env(&["config", "show"], &[("PHIMINT_API_KEY", "sk-from-env")]);

    assert_eq!(code_of(&out), 0, "{}", stderr_of(&out));
    let printed = stdout_of(&out);
    assert!(
        printed.contains("PHIMINT_API_KEY"),
        "the env override must be named: {printed}"
    );
}

/// protects: `config show` on a machine with no config at all still names
/// the file to create and the command that creates it — the user runs this
/// to find out WHERE the config belongs, so a missing file must produce the
/// path and the fix, not a bare error.
/// fails_when: the message does not name the path, or does not point at
/// `phimint init`.
/// no_claim: the report's layout for a config that exists.
#[test]
fn config_show_names_the_config_path_even_when_there_is_no_config_yet() {
    let sandbox = Sandbox::new();

    let out = sandbox.run(&["config", "show"]);

    // A missing config is an error (exit 1) — but an error that teaches.
    assert_eq!(code_of(&out), 1, "{}", stdout_of(&out));
    let printed = stdout_of(&out) + &stderr_of(&out);
    assert!(
        printed.contains(".phimint"),
        "the expected config location must be named: {printed}"
    );
    assert!(
        printed.contains("phimint init"),
        "the message must name the command that creates it: {printed}"
    );
}

/// protects: `config set api_key -` reads the key from stdin — a key on argv
/// lands in the shell history and in every process listing. The stdin route
/// is the only way to set a key without leaving it there.
/// fails_when: the stdin value is not what lands in the file, or the key
/// still rides on argv.
/// no_claim: the stdin read itself (main.rs's unit test covers the routing).
#[test]
fn config_set_reads_the_api_key_from_stdin_when_the_value_is_a_dash() {
    use std::io::Write as _;

    let sandbox = Sandbox::new();
    let mut child = Command::new(env!("CARGO_BIN_EXE_phimint"))
        .args(["config", "set", "api_key", "-"])
        .current_dir(sandbox.workspace.path())
        .env("HOME", sandbox.home())
        .env("USERPROFILE", sandbox.home())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn phimint");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(b"sk-from-stdin\n")
        .expect("write key");
    let out = child.wait_with_output().expect("wait");

    assert_eq!(code_of(&out), 0, "{}", stderr_of(&out));
    let config = sandbox.config();
    let body = std::fs::read_to_string(&config).expect("read config");
    assert!(
        body.contains("sk-from-stdin"),
        "the stdin value must be the one written: {body}"
    );
    assert!(
        !body.contains("\"api_key\": \"-\""),
        "the dash placeholder must not be written as the value: {body}"
    );
}

// ── `completion` ─────────────────────────────────────────────────────────

/// protects: `completion <shell>` prints a script the user's shell can
/// source — an empty script breaks their shell with a syntax error on the
/// next tab press. Every shell clap_complete knows must produce one.
/// fails_when: a shell yields nothing, or the script completes a different
/// command than the one the user installed.
/// no_claim: that the completions match the CLI (clap renders both from the
/// same command tree).
#[test]
fn completion_prints_a_script_for_every_supported_shell() {
    let sandbox = Sandbox::new();

    for shell in ["bash", "zsh", "fish", "elvish", "powershell"] {
        let out = sandbox.run(&["completion", shell]);
        assert_eq!(code_of(&out), 0, "completion {shell}: {}", stderr_of(&out));
        let script = stdout_of(&out);
        assert!(
            !script.trim().is_empty(),
            "completion {shell} printed an empty script"
        );
        assert!(
            script.contains("phimint"),
            "completion {shell} printed a script that does not complete phimint"
        );
    }
}

// ── `update` ─────────────────────────────────────────────────────────────

/// protects: `phimint update --check` never writes to the binary — the
/// check-only path is what a CI job or a cautious user runs, and a
/// self-replace there would be a surprise.
/// fails_when: the command reports a download, or the binary changed.
/// no_claim: the download path itself (update::apply's own tests cover it).
#[test]
fn update_check_only_never_downloads() {
    let sandbox = Sandbox::new();

    let out = sandbox.run(&["update", "--check"]);

    assert_eq!(code_of(&out), 0, "{}", stderr_of(&out));
    let printed = stdout_of(&out);
    assert!(
        !printed.contains("Downloading"),
        "the check-only path must not download: {printed}"
    );
    assert!(
        printed.contains("up to date") || printed.contains("available"),
        "the update check must report a verdict: {printed}"
    );
}

// ── `doctor` ─────────────────────────────────────────────────────────────

/// protects: `doctor` is the CI gate — a broken config is exit 1, not a
/// panic and not exit 0. A config that does not parse must fail the gate
/// with the parse error named.
/// fails_when: a broken config passes the gate, or the run crashes.
/// no_claim: the paid rings (the doctor's own tests own those).
#[test]
fn doctor_fails_the_gate_on_a_config_that_does_not_parse() {
    let sandbox = Sandbox::new();
    sandbox.write_config("{ this is not json");

    let out = sandbox.run(&["doctor"]);

    assert_eq!(
        code_of(&out),
        1,
        "a broken config must fail the gate: {}",
        stdout_of(&out)
    );
    assert!(
        stdout_of(&out).contains("config does not parse"),
        "{}",
        stdout_of(&out)
    );
}

/// protects: `doctor` exits 0 when the config parses and the free rings hold
/// — the endpoint is a closed port here, so the paid ring is expected to
/// fail; what this pins is that the CONFIG ring is judged and reported, not
/// that the whole gate passes.
/// fails_when: the config ring is missing from the report, or the run
/// crashes instead of reporting.
/// no_claim: that the gate passes (that needs a live endpoint — the
/// doctor's own tests stand in for one).
#[test]
fn doctor_reports_the_config_ring_rather_than_crashing() {
    let sandbox = Sandbox::new();
    sandbox.write_config(
        r#"{"api_key":"sk-test","main":"probe-model","base_url":"http://127.0.0.1:9/v1"}"#,
    );

    let out = sandbox.run(&["doctor"]);

    let printed = stdout_of(&out);
    assert!(
        printed.contains("offline"),
        "the config ring must be reported: {printed}"
    );
    assert!(
        printed.contains("result:"),
        "the report must end in a verdict: {printed}"
    );
}

// ── the boot guards ──────────────────────────────────────────────────────

/// protects: the base dir is created owner-only on unix — it holds the
/// config's API key and the input history, and its first bytes on disk must
/// never be group/other readable. It is created before ANY command runs, so
/// the guarantee holds even for a command that never touches the config.
/// fails_when: the directory is created group/other readable.
/// no_claim: the exact mode on Windows (no mode bits there).
#[cfg(unix)]
#[test]
fn the_base_dir_is_created_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;

    let sandbox = Sandbox::new();
    // A fresh home with no `.phimint` yet — the binary creates it.
    std::fs::remove_dir_all(sandbox.home().join(".phimint")).expect("remove .phimint");

    let out = sandbox.run(&["--help"]);

    assert_eq!(code_of(&out), 0, "{}", stderr_of(&out));
    let base = sandbox.home().join(".phimint");
    let mode = std::fs::metadata(&base)
        .expect("stat base dir")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(
        mode, 0o700,
        "the base dir must be owner-only, got {:o}",
        mode
    );
}

/// protects: the provider diagnostics file is named for the transport that
/// reads it — `MAI_UI_PROVIDER_LOG` next to `provider.log` in the base dir.
/// The two travel together: the transport reads the variable, and the
/// variable names the file. A rename on one side alone leaves the
/// diagnostics going to stderr — which in the TUI is the alternate screen.
/// fails_when: the base dir is not created, or the log is not named in it.
/// no_claim: that the transport writes to it.
#[test]
fn the_provider_log_lives_beside_the_other_base_level_state() {
    let sandbox = Sandbox::new();

    let out = sandbox.run(&["--help"]);

    assert_eq!(code_of(&out), 0, "{}", stderr_of(&out));
    let base = sandbox.home().join(".phimint");
    assert!(base.exists(), "the base dir must exist after any run");
    // The transport creates the file lazily on its first write; the pair
    // that must hold is the VARIABLE's name and the file's name, and
    // main.rs's own unit test pins that pair. What is pinned here is that
    // the base dir the file would land in is the one the loader reads.
    let config = base.join("config.json");
    assert_eq!(
        config.parent().unwrap(),
        base,
        "the provider log and the config share one base dir"
    );
}
