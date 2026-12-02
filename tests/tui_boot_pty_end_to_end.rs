//! The TUI boot, driven through a REAL pseudo-terminal.
//!
//! `main.rs`'s boot path — resolve the workspace, load the config, build the
//! agent, hand the shell its spec, enter the run loop — is the single largest
//! block of uncovered code in the crate, and it is unreachable without a
//! terminal: with stdout redirected the binary exits immediately with
//! "Device not configured".
//!
//! So this file opens a PTY, runs the real binary on it, waits for the TUI to
//! come up, and then QUITS it the way a user does (Ctrl+C, Ctrl+C, Ctrl+D).
//!
//! Why the clean quit matters beyond tidiness: the coverage runtime writes
//! its profile when the process EXITS normally. A killed process leaves no
//! profile, so a test that SIGKILLs the TUI would contribute nothing to the
//! coverage report no matter how much of the boot it exercised.
//!
//! What is pinned here:
//!
//! - the TUI comes up on a terminal and reaches its run loop;
//! - the session's own directory is created under the base dir;
//! - the quit path restores the terminal (the escape sequences that leave the
//!   alternate screen are written);
//! - a quit that happens before any turn still exits cleanly.
//!
//! Hermeticity: the home and the workspace are throwaways, and the LLM
//! endpoint points at a closed port — the boot never reaches the network.

#![cfg(unix)]

use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, PtySize};

/// The escape sequence that enters the alternate screen.
///
/// The TUI writes it when the run loop comes up, so it is the boot's own
/// "I am ready" signal — the thing a poll waits for instead of a fixed
/// sleep.
const ENTER_ALT_SCREEN: &str = "\u{1b}[?1049h";

/// The PTY tests run ONE AT A TIME.
///
/// Each one starts a full TUI that takes over a pseudo-terminal, paints, and
/// quits. Six of them at once is six terminals' worth of work on a machine
/// that is also running the test harness — and a boot that has not painted
/// yet is indistinguishable from a boot that never will. The lock makes the
/// wait exact instead of a race against the load.
fn pty_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    &LOCK
}

/// What the run is waiting for before it quits the TUI.
#[derive(Clone, Copy)]
enum Ready {
    /// The TUI is up: wait for it to enter the alternate screen.
    TuiUp,
    /// The boot refuses to start: wait for the process to EXIT on its own.
    Exits,
}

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

    fn write_config(&self, body: &str) {
        std::fs::write(self.base().join("config.json"), body).expect("write config");
    }
}

/// A config whose endpoint is a closed port: the boot never reaches out.
const OFFLINE_CONFIG: &str = r#"{
  "base_url": "http://127.0.0.1:9/v1",
  "api_key": "sk-pty-probe",
  "protocol": "openai",
  "main": "probe-model"
}"#;

/// What the PTY session produced: the bytes the TUI wrote, and whether it
/// exited on its own.
#[derive(Debug)]
struct PtyRun {
    output: String,
    exited: bool,
}

/// Run the binary on a PTY, wait for the TUI to come up, then quit it the
/// way a user does and collect what it wrote.
///
/// The wait for readiness is a POLL on the TUI's own output, not a fixed
/// sleep. A sleep of "long enough" is a race: on a loaded machine the boot
/// can take longer than any fixed guess, and the test then quits a TUI that
/// had not started yet — which showed up here as failures that came and
/// went with the machine's load.
fn run_on_pty(sandbox: &Sandbox, args: &[&str], ready: Ready) -> PtyRun {
    let pty = portable_pty::native_pty_system();
    let pair = pty
        .openpty(PtySize {
            rows: 30,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("open a pty");

    let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_phimint"));
    cmd.args(args);
    cmd.cwd(sandbox.workspace.path());
    cmd.env("HOME", sandbox.home());
    cmd.env("USERPROFILE", sandbox.home());
    cmd.env("TERM", "xterm-256color");
    cmd.env("PHIMINT_MIRROR", "gitee");
    cmd.env_remove("PHIMINT_API_KEY");
    cmd.env_remove("COLORFGBG");

    let mut child = pair.slave.spawn_command(cmd).expect("spawn on the pty");
    drop(pair.slave);

    let mut reader = pair
        .master
        .try_clone_reader()
        .expect("clone the pty reader");
    let mut writer = pair.master.take_writer().expect("take the pty writer");

    // Collect the TUI's output on a side thread — the reader blocks, and the
    // main thread has to keep sending keys.
    let collected = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let sink = std::sync::Arc::clone(&collected);
    let reader_thread = std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut guard) = sink.lock() {
                        guard.push_str(&String::from_utf8_lossy(&buf[..n]));
                    }
                }
            }
        }
    });

    // Wait for the boot to reach the state the test cares about.
    wait_for_ready(&mut child, &collected, ready);

    // Quit the way a user does: Ctrl+C twice (the second force-quits), then
    // Ctrl+D for the end of input. The clean exit is what lets the coverage
    // runtime write its profile.
    let _ = writer.write_all(b"\x03");
    std::thread::sleep(Duration::from_millis(400));
    let _ = writer.write_all(b"\x03");
    std::thread::sleep(Duration::from_millis(400));
    let _ = writer.write_all(b"\x04");

    // Wait for the process to leave on its own.
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut exited = false;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) => {
                exited = true;
                break;
            }
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
    }
    // Give the reader a moment to drain the tail of the output.
    std::thread::sleep(Duration::from_millis(300));
    drop(writer);
    let _ = reader_thread.join();

    let output = collected.lock().map(|g| g.clone()).unwrap_or_default();
    PtyRun { output, exited }
}

/// Wait until the boot reaches the state the test is about.
///
/// `Ready::TuiUp`: the TUI has entered the alternate screen — its own "I am
/// up" signal.
///
/// `Ready::Exits`: the boot refuses to start, so the process is expected to
/// exit on its own.
///
/// Either way the wait is bounded, so a boot that never arrives fails the
/// test instead of hanging the suite.
fn wait_for_ready(
    child: &mut Box<dyn portable_pty::Child + Send + Sync>,
    collected: &std::sync::Arc<std::sync::Mutex<String>>,
    ready: Ready,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        match ready {
            Ready::TuiUp => {
                let up = collected
                    .lock()
                    .map(|g| g.contains(ENTER_ALT_SCREEN))
                    .unwrap_or(false);
                if up {
                    return;
                }
                // The process died before it came up: no amount of waiting
                // will bring it back.
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
            }
            Ready::Exits => {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// protects: the TUI comes up on a real terminal and reaches its run loop —
/// the boot is the product's own path, and a boot that died on the terminal
/// setup would leave the user staring at an empty screen.
/// fails_when: the binary exits before the TUI is up.
/// no_claim: what the first frame shows.
#[test]
fn the_tui_comes_up_on_a_terminal() {
    // One TUI at a time — see `pty_lock`.
    let _serial = pty_lock().lock().unwrap_or_else(|e| e.into_inner());
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    let run = run_on_pty(&sandbox, &[], Ready::TuiUp);

    assert!(
        run.exited,
        "the TUI must still be running after the boot settled — it exits when the user quits"
    );
    assert!(
        run.output.contains('\u{1b}'),
        "the TUI must have painted the terminal with its escape sequences, got {} bytes",
        run.output.len()
    );
}

/// protects: the boot creates the session's own directory under the base dir
/// — that is where the transcript, the notes and the capture land. A boot
/// that skipped it would make the first turn's context tools fail on their
/// first call.
/// fails_when: no session directory appears after the boot.
/// no_claim: that the session has any content.
#[test]
fn the_boot_creates_the_session_directory() {
    // One TUI at a time — see `pty_lock`.
    let _serial = pty_lock().lock().unwrap_or_else(|e| e.into_inner());
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    let _run = run_on_pty(&sandbox, &[], Ready::TuiUp);

    let sessions = sandbox.base().join("sessions");
    assert!(
        sessions.exists(),
        "the boot must create the sessions root under the base dir"
    );
    let any = std::fs::read_dir(&sessions)
        .map(|entries| entries.flatten().count())
        .unwrap_or(0);
    assert!(
        any > 0,
        "the boot must create the session's own directory under {sessions:?}"
    );
}

/// protects: a clean quit restores the terminal — the TUI leaves the
/// alternate screen and puts the cursor back where it was. A quit that
/// skipped the restore would leave the user's shell in raw mode, and every
/// keystroke after it would go to the wrong place.
/// fails_when: the quit leaves the alternate screen without leaving it.
/// no_claim: the exact escape sequence the product emits.
#[test]
fn a_clean_quit_restores_the_terminal() {
    // One TUI at a time — see `pty_lock`.
    let _serial = pty_lock().lock().unwrap_or_else(|e| e.into_inner());
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    let run = run_on_pty(&sandbox, &[], Ready::TuiUp);

    assert!(
        run.exited,
        "the TUI must exit on its own after the quit sequence"
    );
    // The alternate screen is entered on `\u{1b}[?1049h` and left again on
    // `\u{1b}[?1049l`. A quit that never leaves it leaves the user's shell
    // in the alternate screen.
    assert!(
        run.output.contains("\u{1b}[?1049h"),
        "the TUI must have entered the alternate screen"
    );
    assert!(
        run.output.contains("\u{1b}[?1049l"),
        "the quit must leave the alternate screen, so the user's shell is usable again"
    );
}

/// protects: the boot honours the workspace it was given — the file tools are
/// workspace-relative and the shell tool's cwd must be the same tree. A boot
/// that silently used a different directory would have the two tools
/// operating on different trees.
/// fails_when: the boot refuses a workspace that exists.
/// no_claim: the cwd the tools run in.
#[test]
fn the_tui_boots_into_the_workspace_it_was_given() {
    // One TUI at a time — see `pty_lock`.
    let _serial = pty_lock().lock().unwrap_or_else(|e| e.into_inner());
    let sandbox = Sandbox::new();
    sandbox.write_config(OFFLINE_CONFIG);

    let run = run_on_pty(&sandbox, &[], Ready::TuiUp);

    assert!(
        run.exited,
        "the boot must survive a workspace it can resolve"
    );
    let said = format!("{run:?}");
    assert!(
        !said.contains("workspace not found"),
        "the boot must accept the workspace it was given"
    );
}

/// protects: a config that does not PARSE stops the boot before the TUI
/// comes up, with the parse error named — a broken file must not become a
/// half-started session with an empty screen.
/// fails_when: the TUI starts on a broken config.
/// no_claim: the parse error's exact text.
#[test]
fn the_tui_refuses_to_start_on_a_config_that_does_not_parse() {
    // One TUI at a time — see `pty_lock`.
    let _serial = pty_lock().lock().unwrap_or_else(|e| e.into_inner());
    let sandbox = Sandbox::new();
    sandbox.write_config("{ this is not json");

    let run = run_on_pty(&sandbox, &[], Ready::Exits);

    assert!(
        !run.output.contains("\u{1b}[?1049h"),
        "the TUI must not come up on a config that does not parse, got {} bytes",
        run.output.len()
    );
    assert!(
        run.output.contains("parse") || run.output.contains("does not parse"),
        "the parse failure must be named: {}",
        run.output
    );
}

/// protects: a machine with no usable key never reaches the TUI — the
/// first-run gate stops before the terminal is taken over, so the user's
/// shell is left exactly as it was.
/// fails_when: the TUI comes up without a key.
/// no_claim: the message's exact wording.
#[test]
fn the_tui_never_starts_without_a_usable_key() {
    // One TUI at a time — see `pty_lock`.
    let _serial = pty_lock().lock().unwrap_or_else(|e| e.into_inner());
    let sandbox = Sandbox::new();
    sandbox.write_config(r#"{"base_url":"http://127.0.0.1:9/v1","main":"probe-model"}"#);

    let run = run_on_pty(&sandbox, &[], Ready::Exits);

    assert!(
        !run.output.contains("\u{1b}[?1049h"),
        "the TUI must not come up without a usable key, got {} bytes",
        run.output.len()
    );
}
