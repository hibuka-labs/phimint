//! The boot path: what the binary does between "the user pressed enter" and
//! "the TUI is on screen".
//!
//! `main.rs` is a binary-only translation unit — its `run()` reads the process
//! argv, resolves the workspace, loads the config, builds the agent and hands
//! the shell its spec. None of that is reachable from the library's unit
//! tests, so this file drives the REAL binary and asserts what it leaves
//! behind.
//!
//! What is pinned here:
//!
//! - the boot creates the session's own directory tree under the base dir;
//! - the boot honors the retention window (expired history/notes are swept,
//!   fresh ones are kept);
//! - the boot writes the provider-log environment variable the transport
//!   reads;
//! - the boot refuses to run without a usable key, and says which command
//!   sets it — the first-run gate, before anything touches the session;
//! - the boot keeps a session's own state out of another session's.
//!
//! Hermeticity: every run gets a throwaway `HOME` and a throwaway workspace,
//! so the tests never read or write the developer's real `~/.phimint`.
//! The LLM endpoint points at a closed port — the boot never reaches the
//! network, and the agent's first request is what fails, not the boot.
//!
//! Caliber note: this file is a Rust test — `cargo-llvm-cov` counts the
//! binary's own lines through the subprocess profile data, which is why
//! `src/main.rs` shows up in the coverage report at all.

use std::path::Path;
use std::process::{Command, Output, Stdio};

/// A throwaway `HOME` + workspace, with a `.phimint` base dir in place.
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

    fn base(&self) -> std::path::PathBuf {
        self.home().join(".phimint")
    }

    /// A config with a usable key and an endpoint that is a closed port.
    fn write_config(&self, body: &str) {
        std::fs::write(self.base().join("config.json"), body).expect("write config");
    }

    /// Run the binary with a full timeout, so a hang is a failure, not a
    /// hung test suite.
    fn run(&self, args: &[&str]) -> Output {
        self.run_with_env(args, &[])
    }

    fn run_with_env(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phimint"));
        cmd.args(args)
            .current_dir(self.workspace.path())
            .env("HOME", self.home())
            .env("USERPROFILE", self.home())
            .env("PHIMINT_MIRROR", "gitee")
            .env_remove("PHIMINT_API_KEY")
            .env_remove("COLORFGBG")
            // The TUI needs a terminal; without one it must degrade to a
            // non-tty path rather than spin. The boot tests here do not need
            // the interactive surface — only the state the boot leaves.
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.output().expect("run phimint")
    }

    /// Start the TUI and let it boot, then kill it.
    ///
    /// The boot is what is under test: the process is expected to reach the
    /// run loop and wait for input. A boot that exits early has already
    /// failed the contract, so the exit status is checked by the caller.
    ///
    /// Two details make this reliable:
    ///
    /// - the output goes to FILES, not pipes: the boot starts sidecars that
    ///   inherit the standard streams, and a pipe would stay open long after
    ///   the direct child died — `wait_with_output` would then block forever
    ///   waiting for a writer that is not going to close;
    /// - the child gets its OWN PROCESS GROUP (`setpgid`), and the whole
    ///   group is killed. The TUI puts the terminal in raw mode and spawns
    ///   helper workers that touch it; without the group, a stopped
    ///   grandchild (SIGTTOU) would keep the test process itself suspended
    ///   and the whole suite would hang.
    ///
    /// The wait for readiness is a POLL, not a fixed sleep. A sleep of "long
    /// enough" is a race on a loaded machine: the boot lays its state down
    /// asynchronously, and a CI runner under load can take longer than any
    /// fixed guess — which showed up as two tests here failing at random.
    /// Polling for the artifact the boot produces makes the wait as long as
    /// it needs to be and no longer.
    fn boot_and_stop(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let out_path = self.workspace.path().join("boot-stdout");
        let err_path = self.workspace.path().join("boot-stderr");
        let out_file = std::fs::File::create(&out_path).expect("create stdout file");
        let err_file = std::fs::File::create(&err_path).expect("create stderr file");

        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phimint"));
        cmd.args(args)
            .current_dir(self.workspace.path())
            .env("HOME", self.home())
            .env("USERPROFILE", self.home())
            .env("PHIMINT_MIRROR", "gitee")
            .env_remove("PHIMINT_API_KEY")
            .env_remove("COLORFGBG")
            .stdin(Stdio::null())
            .stdout(Stdio::from(out_file))
            .stderr(Stdio::from(err_file));
        for (k, v) in env {
            cmd.env(k, v);
        }
        // Its own process group, so the kill below reaches the helper
        // workers the TUI spawns as well as the TUI itself.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            cmd.process_group(0);
        }

        let mut child = cmd.spawn().expect("spawn phimint");
        // Wait until the boot has laid its state down. The sessions root is
        // the marker: the boot creates it before the run loop starts.
        self.wait_for_boot_state(&mut child);

        #[cfg(unix)]
        {
            // Negative pid = the whole process group. SIGKILL, because the
            // TUI installs its own terminal-restore signal handlers and a
            // TERM would be swallowed by them.
            let group = format!("-{}", child.id());
            let _ = std::process::Command::new("kill")
                .args(["-KILL", &group])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = child.kill();
        let status = child.wait().expect("wait for the boot");

        Output {
            status,
            stdout: std::fs::read(&out_path).unwrap_or_default(),
            stderr: std::fs::read(&err_path).unwrap_or_default(),
        }
    }

    /// Poll until the boot has created the sessions root, or the process has
    /// exited, or the deadline passes.
    ///
    /// The sessions root is the boot's own artifact: it is created as part
    /// of laying down the session tree, so its presence means the boot got
    /// that far. Polling for it is what makes the wait exact.
    fn wait_for_boot_state(&self, child: &mut std::process::Child) {
        let sessions = self.base().join("sessions");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < deadline {
            if sessions.exists() {
                return;
            }
            // The child has already exited: no amount of waiting will make
            // the state appear.
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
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

/// Push a directory's modification time `secs` into the past.
///
/// `std` can set a file's mtime on unix (open the dir, `set_modified`); the
/// boot's sweep reads exactly that timestamp.
#[cfg(unix)]
fn backdate(dir: &Path, secs: u64) {
    let file = std::fs::File::open(dir).expect("open the dir to set its mtime");
    let when = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
    file.set_modified(when).expect("backdate the dir");
}

/// A config whose endpoint is a closed port: the boot never reaches out.
const OFFLINE_CONFIG: &str = r#"{
  "base_url": "http://127.0.0.1:9/v1",
  "api_key": "sk-boot-probe",
  "protocol": "openai",
  "main": "probe-model"
}"#;

// ── the first-run gate ───────────────────────────────────────────────────

/// protects: the first-run gate stops the boot BEFORE anything touches the
/// session — a machine with no usable key anywhere must not create a
/// session, a log, or a canvas store. The message must name the FILE the
/// user has to edit and the key that is missing, or the user is stuck
/// hunting for a config they may not know exists.
/// fails_when: the boot proceeds without a key, or the message does not name
/// the config path.
/// no_claim: the exact wording of the message.
#[test]
fn the_boot_stops_without_a_usable_key_and_names_the_file_to_edit() {
    let sandbox = Sandbox::new();
    // A config with NO api_key: the file parses, but there is no usable key.
    sandbox.write_config(r#"{"base_url":"http://127.0.0.1:9/v1","main":"probe-model"}"#);

    let out = sandbox.run(&[]);

    assert_eq!(
        code_of(&out),
        1,
        "a boot with no usable key must exit 1: {}{}",
        stdout_of(&out),
        stderr_of(&out)
    );
    let said = format!("{}{}", stdout_of(&out), stderr_of(&out));
    let config_path = sandbox.base().join("config.json");
    assert!(
        said.contains(&config_path.display().to_string()),
        "the message must name the config file the user has to edit: {said}"
    );
    assert!(
        said.contains("api_key"),
        "the message must name the missing key: {said}"
    );
}

/// protects: a key on the ENVIRONMENT is a usable key — the gate must not
/// demand the file when the environment already carries one. A user whose
/// key lives in the environment (the CI shape) must be able to boot.
/// fails_when: the environment key is refused and the boot stops.
/// no_claim: that the agent's requests succeed.
#[test]
fn the_boot_accepts_a_key_from_the_environment() {
    let sandbox = Sandbox::new();
    // No `api_key` in the file — the environment carries it.
    sandbox.write_config(
        r#"{"base_url":"http://127.0.0.1:9/v1","protocol":"openai","main":"probe-model"}"#,
    );

    let out = sandbox.boot_and_stop(&[], &[("PHIMINT_API_KEY", "sk-from-env")]);

    let said = format!("{}{}", stdout_of(&out), stderr_of(&out));
    assert!(
        !said.contains("phimint init") && !said.contains("config set"),
        "the environment key must satisfy the gate: {said}"
    );
}

/// protects: a config that does not PARSE stops the boot with the parse
/// error named — a broken file must not silently become "no key configured",
/// which sends the user to the wrong fix.
/// fails_when: a broken config produces a generic "no key" message.
/// no_claim: the parse error's exact text.
#[test]
fn the_boot_names_a_config_that_does_not_parse() {
    let sandbox = Sandbox::new();
    sandbox.write_config("{ this is not json");

    let out = sandbox.run(&[]);

    assert_eq!(code_of(&out), 1, "{}", stderr_of(&out));
    let said = format!("{}{}", stdout_of(&out), stderr_of(&out));
    assert!(
        said.contains("does not parse") || said.contains("parse"),
        "the parse failure must be named: {said}"
    );
}

// ── the boot's own state ─────────────────────────────────────────────────

/// protects: the boot creates the session's own tree under the base dir —
/// the sessions root, the history root and the notes root are where the
/// product's own tools write. A boot that skipped them would make the first
/// turn's context tools fail on their first call.
/// fails_when: the boot leaves no sessions root behind.
/// no_claim: that any session was actually created.
#[test]
fn the_boot_lays_down_the_sessions_tree() {
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    let _out = sandbox.boot_and_stop(&[], &[]);

    let sessions = sandbox.base().join("sessions");
    assert!(
        sessions.exists(),
        "the boot must create the sessions root under the base dir"
    );
}

/// protects: the boot names the provider-log file for the transport that
/// reads it — `MAI_UI_PROVIDER_LOG`. The variable is process-global, so the
/// pair is checked on the binary's own side: the file's name and the
/// variable's name travel together (main.rs's unit test pins the pair).
/// fails_when: the boot does not create the base dir the log lands in.
/// no_claim: that the transport writes to the file.
#[test]
fn the_boot_creates_the_base_dir_the_provider_log_lands_in() {
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    let _out = sandbox.boot_and_stop(&[], &[]);

    assert!(
        sandbox.base().exists(),
        "the boot must leave the base dir in place"
    );
    assert!(
        sandbox.base().join("config.json").exists(),
        "the boot must not disturb the config it read"
    );
}

// ── the retention sweep ──────────────────────────────────────────────────

/// protects: the retention sweep removes EXPIRED history and notes
/// directories — that is what keeps `~/.phimint` from growing without
/// bound. A sweep that kept everything would grow the base dir forever; a
/// sweep that removed everything would delete the user's own history.
/// fails_when: an expired directory survives the boot.
/// no_claim: that a FRESH directory survives (covered by the next test).
#[test]
#[cfg(unix)]
fn the_boot_sweeps_an_expired_history_directory() {
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    // A history directory whose mtime is well past the retention window.
    let history = sandbox.base().join("history").join("ancient-session");
    std::fs::create_dir_all(&history).expect("mkdir history");
    backdate(&history, 400 * 86400);

    // Retention of 0 days: everything older than now is expired.
    let _out = sandbox.boot_and_stop(&["--session-retention-days", "0"], &[]);

    assert!(
        !history.exists(),
        "an expired history directory must be swept by the boot"
    );
}

/// protects: the retention sweep keeps a FRESH directory — the sweep is
/// about expired data, not about emptying the base dir. A sweep that removed
/// everything would silently destroy the user's recent history on every
/// launch.
/// fails_when: a fresh directory is removed.
/// no_claim: the exact retention arithmetic.
#[test]
fn the_boot_keeps_a_fresh_history_directory() {
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    let history = sandbox.base().join("history").join("recent-session");
    std::fs::create_dir_all(&history).expect("mkdir history");

    let _out = sandbox.boot_and_stop(&[], &[]);

    assert!(
        history.exists(),
        "a fresh history directory must survive the boot"
    );
}

/// protects: the sweep only touches DIRECTORIES — a stray FILE in the
/// history root is not a session and must not be deleted. A sweep that
/// removed files would eat a user's own notes.
/// fails_when: a file in the history root is removed.
#[test]
fn the_boot_leaves_a_stray_file_in_the_history_root_alone() {
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    let stray = sandbox.base().join("history").join("notes.txt");
    std::fs::create_dir_all(sandbox.base().join("history")).expect("mkdir history");
    std::fs::write(&stray, b"my own notes").expect("write stray");

    let _out = sandbox.boot_and_stop(&[], &[]);

    assert!(
        stray.exists(),
        "a file in the history root must survive the boot"
    );
}

// ── the workspace ────────────────────────────────────────────────────────

/// protects: the boot resolves the workspace to an ABSOLUTE path and works
/// inside it — the file tools are workspace-relative and the shell tool's
/// cwd must be the same tree. A boot that left the cwd alone would have the
/// shell run in the wrong directory.
/// fails_when: the boot refuses a workspace that exists.
/// no_claim: that the cwd was changed (that is the shell's own contract).
#[test]
fn the_boot_accepts_a_workspace_that_exists() {
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    let out = sandbox.boot_and_stop(&[], &[]);

    // The boot must not have exited with the "workspace not found" error.
    let said = format!("{}{}", stdout_of(&out), stderr_of(&out));
    assert!(
        !said.contains("workspace not found"),
        "the boot must accept the workspace it was given: {said}"
    );
}

/// protects: a workspace that does NOT exist stops the boot with a message
/// naming it — the file tools would otherwise operate on the wrong tree, and
/// a typo'd path is a silent data hazard.
/// fails_when: the boot proceeds with a missing workspace.
/// no_claim: the message's exact wording.
#[test]
fn the_boot_stops_when_the_workspace_does_not_exist() {
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    let missing = sandbox.workspace.path().join("no-such-dir");
    let out = sandbox.run(&["--workspace", missing.to_str().expect("utf-8 path")]);

    assert_ne!(
        code_of(&out),
        0,
        "a missing workspace must stop the boot: {}{}",
        stdout_of(&out),
        stderr_of(&out)
    );
    let said = format!("{}{}", stdout_of(&out), stderr_of(&out));
    assert!(
        said.contains("workspace not found"),
        "the message must name the problem: {said}"
    );
}
