//! The phimint CLI surface: every flag and subcommand, extracted from
//! main.rs so the parse surface is testable and the binary stays a thin
//! shell.
//!
//! `init` and `config` (show/set) are the install-onboarding commands
//! (notes/install-onboarding-design.md, decisions 2/3/6): the installer
//! calls `phimint init --if-missing`, and a user who prefers the command
//! line to an editor fills the key with `phimint config set api_key <key>`.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::agent::PromptStyleMode;
use crate::agent::wrap_up::WrapUpWindow;
use crate::model::config_cmd::WRITABLE_MEMBERS;
use crate::session::scope;

#[derive(Parser)]
#[command(
    name = "phimint",
    version,
    about = "AI coding agent built on phi-agent"
)]
pub struct Cli {
    /// Workspace directory to operate in (default: current directory)
    #[arg(short, long, default_value = ".")]
    pub workspace: PathBuf,

    /// Model name (session-scoped selection: overrides the `model` pointer
    /// and the configured main tier for this run; never persisted)
    #[arg(long)]
    pub model: Option<String>,

    /// Lite model name (overrides lite tier)
    #[arg(long)]
    pub lite_model: Option<String>,

    /// Advanced model name (overrides advanced tier)
    #[arg(long)]
    pub advanced_model: Option<String>,

    /// API base URL (overrides default base_url)
    #[arg(long)]
    pub base_url: Option<String>,

    /// API key (overrides default api_key)
    #[arg(long)]
    pub api_key: Option<String>,

    /// API protocol (overrides default protocol)
    #[arg(long)]
    pub protocol: Option<String>,

    /// System prompt style: `auto` (default, model-based selection),
    /// `principle`, or `balanced`. Overrides `agent.prompt_style.mode` for
    /// this process only; `PHIMINT_PROMPT_STYLE` provides the same override
    /// for headless harnesses.
    #[arg(long, value_name = "auto|principle|balanced")]
    pub prompt_style: Option<PromptStyleMode>,

    /// Model config file path (overrides default locations)
    #[arg(long)]
    pub config: Option<String>,

    /// Approval mode (initial): `auto` (default), `ask` (prompt on writes/risky
    /// shell), or `deny` (reject all writes). Shift+Tab toggles auto/ask at runtime.
    #[arg(long, default_value = "auto")]
    pub approval: String,

    /// Shell command timeout in milliseconds
    #[arg(long, default_value_t = 120_000)]
    pub shell_timeout_ms: u64,

    /// Which engine the code cell runs on. `auto` (default) uses Python 3 when
    /// it is installed and falls back to the embedded QuickJS sandbox
    /// otherwise. `js` forces QuickJS even on a machine that has Python — for
    /// exercising the fallback. The same choice can be set with
    /// `PHIMINT_CODE_BACKEND=js`.
    #[arg(
        long = "code-backend",
        default_value = "auto",
        value_parser = clap::builder::PossibleValuesParser::new(["auto", "js"])
    )]
    pub code_backend: String,

    /// Session ID (defaults to PHI_SESSION_ID env, else auto-generated).
    /// Reuse the same ID across runs to append turns to the same log directory.
    #[arg(long, conflicts_with = "resume")]
    pub session: Option<String>,

    /// Resume a previous session. Shows an interactive picker to choose from
    /// recent sessions. Conflicts with --session.
    #[arg(long)]
    pub resume: bool,

    /// Log level for the session.log file (debug/info/warn/error)
    #[arg(long, default_value = "info")]
    pub log_level: String,

    /// Frame-log instrument trio (`frames.txt` offscreen flipbook, `perf.log`
    /// per-frame render CSV, `composer.log` composer state) — one instrument,
    /// switched together. Default `off`: the trio is large and only useful when
    /// debugging the TUI itself; pass `on` to capture it for this run.
    #[arg(long, default_value = "off")]
    pub frame_log: String,

    /// Screen-integrity forensics: once a second while idle, ask the terminal
    /// where the cursor is and compare it with where the app parked the
    /// composer caret. A drift means the real terminal grid moved under the
    /// diff renderer — the "composer band vanished, Ctrl+L fixes it" family.
    /// Findings land in the session log; the probe never repaints on its own.
    /// Default `on` (one DSR round-trip per idle second while armed) — the
    /// drift is rare and hard to reproduce, so a session without it armed
    /// cannot report the evidence after the fact. Pass `off` to disarm.
    #[arg(long, default_value = "on")]
    pub screen_probe: String,

    /// Color scheme for the startup banner: `auto` (default, detects terminal
    /// background), `dark` or `light` (override).
    #[arg(long, default_value = "auto")]
    pub color_scheme: String,

    /// Show the startup banner (default: `on`; set to `off` to suppress it).
    #[arg(long, default_value = "on")]
    pub banner: String,

    /// Thinking/reasoning budget in tokens (default: 8192).
    /// Controls how many tokens the model can use for internal reasoning.
    #[arg(long, default_value_t = 8192)]
    pub thinking_budget: u64,

    /// Reasoning effort level: none/low/medium/high/xhigh/max (default: medium).
    /// Controls the depth of model's reasoning. Higher = more thorough but slower.
    #[arg(long, default_value = "medium")]
    pub reasoning_effort: String,

    /// Work-room token budget for context windows (tokens of conversation
    /// space ABOVE the fixed window base). Window rotation + history/notes
    /// tools replace LLM summarization; this is now the default mode. Bare
    /// `--token-budget` or omitting the flag uses the default (210K,
    /// aligned with Codex's ~256K context window × 90% minus base overhead).
    #[arg(
        long,
        num_args(0..=1),
        default_missing_value = "210000",
        default_value = "210000"
    )]
    pub token_budget: usize,

    /// Days to retain session history and notes (default: 30).
    /// Expired data is cleaned up at startup.
    ///
    /// Deliberately tied to `scope::RECENT_DAYS`: the resume
    /// picker's default view reaches back a month, so the data has to
    /// survive a month or the window has nothing to show.
    #[arg(long, default_value_t = scope::RECENT_DAYS as i64)]
    pub session_retention_days: i64,

    /// Wrap-up nudge window: consecutive turns with no reply text before the
    /// nudge fires (default 20; `config.json`'s `agent.wrap_up_nudge` sets it
    /// standing). `0` or `off` silences the nudge entirely.
    #[arg(long, value_name = "N|off")]
    pub wrap_up_nudge: Option<WrapUpWindow>,

    /// Tool-face profile: which tools ride the wire, which are named-only,
    /// which mount on events. An embedded name (`face-default`, `face-lite`)
    /// or a path to a profile JSON (debug). Default: `face-default`.
    /// Behavior declared by the profile beats `config.json`.
    #[arg(long, value_name = "NAME|PATH")]
    pub profile: Option<String>,

    /// One-shot task mode (benchmark / CI / scripted agent): the wrap-up
    /// nudge stays quiet — a long silent stretch there is the agent working,
    /// not a user left hanging. An explicit `--wrap-up-nudge` still wins.
    #[arg(long)]
    pub autonomous: bool,

    /// Drop the `AskUser` picker from this run's tool face (default keeps
    /// it): an unattended batch run (SWE harness) must never stall on a
    /// human picker. Same effect as a face without `AskUser` — the prompt
    /// and roster teaching follow the tool away.
    #[arg(long)]
    pub no_ask_user: bool,

    /// Force the red-test guard on for this run: a shell result that reports
    /// failing tests gets one machine-written hint line appended (hint only,
    /// never blocks). On by default only on `face-lite`;
    /// `PHIMINT_RED_TEST_GUARD=1` is the env twin. A batch run on the
    /// default face (SWE) passes this to keep the closing discipline.
    #[arg(long)]
    pub red_test_guard: bool,

    /// Evaluation guard for benchmark runs (SWE-bench-Live): appends the
    /// evaluation-integrity rule to the system prompt and builds `WebFetch`
    /// with the answer-host blocklist (github.com, huggingface.co, …).
    /// Off by default; `PHIMINT_EVAL_GUARD=1` is the env twin for harnesses
    /// that cannot pass flags.
    #[arg(long)]
    pub eval_guard: bool,

    /// Force the spiral throttle on for this run (burn-detection history
    /// rollback against runaway loops). On by default only on `face-lite`;
    /// `agent.throttle` config sets the knobs. A batch run on the default
    /// face (SWE) passes this to keep the rollback guard.
    #[arg(long)]
    pub throttle: bool,

    /// Skip the automatic update check on startup.
    #[arg(long)]
    pub no_update_check: bool,

    /// Verbose transcript: draw every tool call and result row. The display
    /// exception lists (tools/display_class.rs) are ignored for this run —
    /// the full pre-hiding view, nothing folded away by presentation rules.
    #[arg(short = 'v', long)]
    pub verbose: bool,

    /// Headless mode (benchmark / CI / scripted agent): run ONE turn without
    /// starting the TUI, write the result JSON, exit. Requires `--prompt-file`.
    #[arg(long)]
    pub headless: bool,

    /// Task description for `--headless`: a file path, or `-` to read stdin.
    #[arg(long, value_name = "PATH")]
    pub prompt_file: Option<PathBuf>,

    /// Where `--headless` writes its result JSON (default: stdout).
    #[arg(long, value_name = "PATH")]
    pub output_json: Option<PathBuf>,

    /// Per-run turn cap for this run (overrides the shipped backstop of 256).
    #[arg(long)]
    pub max_turns: Option<u32>,

    /// Wall-clock deadline for the whole `--headless` run, in seconds.
    /// On expiry the run is cancelled and reported as `finish_reason: timeout`.
    #[arg(long)]
    pub timeout: Option<u64>,

    /// Subcommands (`phimint update`) that run without starting the TUI.
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Check for a new phimint version and update this binary.
    ///
    /// Standalone installs (curl installer) self-replace; installs owned by
    /// brew/npm/cargo print their package manager's upgrade command instead.
    Update {
        /// Only report whether an update is available; never download.
        #[arg(long)]
        check: bool,
    },

    /// Remove phimint and the data it left behind.
    ///
    /// The binary goes back to the channel that owns it (brew/npm/cargo run
    /// their own uninstall; a standalone install is deleted here). Then
    /// `~/.phimint/` is removed — that tree holds your API key and sessions,
    /// which no package manager knows about — and the Windows user-PATH entry
    /// the installer added is dropped.
    Uninstall {
        /// Keep ~/.phimint (config, sessions, history, notes).
        #[arg(long)]
        keep_data: bool,

        /// Skip the confirmation prompt.
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// Write the config skeleton without starting the TUI.
    ///
    /// The installer runs `phimint init --if-missing` after placing the
    /// binary; an existing config is never touched.
    Init {
        /// Only report when the file is created — quiet when a config is
        /// already there (the installer's mode).
        #[arg(long)]
        if_missing: bool,
    },

    /// Inspect or edit the config file without starting the TUI.
    Config {
        /// `show` (default) prints the config with the API key masked;
        /// `set` writes one member.
        #[command(subcommand)]
        action: Option<ConfigAction>,
    },

    /// Diagnose the configured model endpoint without starting the TUI.
    ///
    /// Three progressive rings — offline (free: config shape and
    /// model/protocol consistency), catalog (`GET /models`), and behind
    /// `--full` a small chat probe plus a tool-call smoke. Each ring names
    /// its breakpoint when it fails (DNS / TLS / 401 / 404 / 429 quota /
    /// timeout), so a dead provider stops being a guessing game. Exits
    /// non-zero when any ring fails — usable as a CI gate.
    Doctor {
        /// Also run the small chat probe (spends a little).
        #[arg(long)]
        full: bool,

        /// Also run the tool-call smoke (implies --full).
        #[arg(long = "tool-call")]
        tool_call: bool,

        /// Which tier's endpoint to diagnose.
        #[arg(
            long,
            default_value = "main",
            value_parser = clap::builder::PossibleValuesParser::new(["main", "lite", "advanced"])
        )]
        tier: String,
    },

    /// Print a shell completion script to stdout.
    ///
    /// The script is generated from the same clap command tree the binary
    /// parses, so it can never drift from the real CLI surface. Install it
    /// with your shell's standard mechanism, e.g.
    /// `source <(phimint completion zsh)`.
    Completion {
        /// The shell to generate the script for.
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
}

#[derive(Subcommand)]
pub enum ConfigAction {
    /// Print the resolved configuration with the API key masked.
    Show,

    /// Set one top-level config member (api_key, base_url, protocol, main).
    Set {
        /// The member to write — the only ones `set` will touch.
        #[arg(value_parser = clap::builder::PossibleValuesParser::new(WRITABLE_MEMBERS))]
        key: String,

        /// The new value. For `api_key`, pass `-` to read the secret from
        /// stdin instead — an argv secret lands in shell history and process
        /// listings.
        value: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// protects: the onboarding subcommands parse exactly as documented —
    /// `init` (with `--if-missing`), `config show`, and `config set` whose
    /// key is restricted to the four writable members. fails_when:
    /// `config set model` (the /model pointer's slot) or any unknown key
    /// parses, or `config set` swallows a missing value. no_claim: what the
    /// commands do once parsed (model::config_cmd pins that).
    #[test]
    fn the_init_and_config_subcommands_parse_and_the_set_key_is_restricted() {
        let cli = Cli::try_parse_from(["phimint", "init"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Init { if_missing: false })
        ));
        let cli = Cli::try_parse_from(["phimint", "init", "--if-missing"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Init { if_missing: true })
        ));

        let cli = Cli::try_parse_from(["phimint", "config", "show"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Config {
                action: Some(ConfigAction::Show)
            })
        ));

        // Bare `phimint config` is the show command.
        let cli = Cli::try_parse_from(["phimint", "config"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Config { action: None })
        ));

        let cli = Cli::try_parse_from(["phimint", "config", "set", "api_key", "sk-test"]).unwrap();
        match cli.command {
            Some(Commands::Config {
                action: Some(ConfigAction::Set { key, value }),
            }) => {
                assert_eq!(key, "api_key");
                assert_eq!(value, "sk-test");
            }
            _ => panic!("expected `config set api_key sk-test`"),
        }

        // The key whitelist is enforced at parse time.
        assert!(
            Cli::try_parse_from(["phimint", "config", "set", "model", "m"]).is_err(),
            "the /model pointer's slot is not a config-set key"
        );
        assert!(
            Cli::try_parse_from(["phimint", "config", "set", "bogus", "v"]).is_err(),
            "an unknown key never parses"
        );
        assert!(
            Cli::try_parse_from(["phimint", "config", "set", "api_key"]).is_err(),
            "a value is required"
        );
        assert!(
            Cli::try_parse_from(["phimint", "config", "bogus"]).is_err(),
            "an unknown config subcommand never parses"
        );
    }

    /// protects: the doctor subcommand parses as documented — free rings by
    /// default, `--full`/`--tool-call` opt into the paid ones, `--tier` is
    /// restricted to the three configured lanes.
    /// fails_when: a typo'd tier parses, or `--tool-call` is silently
    /// dropped. no_claim: what the probes report (doctor_cmd/model tests).
    #[test]
    fn the_doctor_subcommand_parses_with_the_probe_flags() {
        let cli = Cli::try_parse_from(["phimint", "doctor"]).unwrap();
        match cli.command {
            Some(Commands::Doctor {
                full,
                tool_call,
                tier,
            }) => {
                assert!(!full);
                assert!(!tool_call);
                assert_eq!(tier, "main");
            }
            _ => panic!("expected `doctor`"),
        }

        let cli = Cli::try_parse_from([
            "phimint",
            "doctor",
            "--full",
            "--tool-call",
            "--tier",
            "lite",
        ])
        .unwrap();
        match cli.command {
            Some(Commands::Doctor {
                full,
                tool_call,
                tier,
            }) => {
                assert!(full);
                assert!(tool_call);
                assert_eq!(tier, "lite");
            }
            _ => panic!("expected `doctor --full --tool-call --tier lite`"),
        }

        assert!(
            Cli::try_parse_from(["phimint", "doctor", "--tier", "bogus"]).is_err(),
            "an unknown tier never parses"
        );
    }

    /// protects: moving the CLI out of main.rs changed nothing — every
    /// legacy flag, default and conflict parses exactly as before.
    /// fails_when: the extraction silently renames a flag, drops a default
    /// or loses the `--session`/`--resume` conflict. no_claim: runtime
    /// behavior behind the flags (main.rs wires those).
    #[test]
    fn the_extraction_kept_the_legacy_surface_intact() {
        let cli = Cli::try_parse_from(["phimint"]).unwrap();
        assert_eq!(cli.workspace, std::path::PathBuf::from("."));
        assert_eq!(cli.token_budget, 210_000);
        assert_eq!(cli.approval, "auto");
        assert!(!cli.no_update_check);
        assert!(cli.command.is_none());

        let cli = Cli::try_parse_from([
            "phimint",
            "--workspace",
            "/w",
            "--model",
            "m",
            "--api-key",
            "k",
            "--config",
            "/c.json",
            "--approval",
            "deny",
            "--token-budget",
            "7000",
            "--no-update-check",
        ])
        .unwrap();
        assert_eq!(cli.workspace, std::path::PathBuf::from("/w"));
        assert_eq!(cli.model.as_deref(), Some("m"));
        assert_eq!(cli.api_key.as_deref(), Some("k"));
        assert_eq!(cli.config.as_deref(), Some("/c.json"));
        assert_eq!(cli.approval, "deny");
        assert_eq!(cli.token_budget, 7000);
        assert!(cli.no_update_check);

        let cli = Cli::try_parse_from(["phimint", "update", "--check"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Update { check: true })
        ));

        let cli = Cli::try_parse_from(["phimint", "uninstall", "--keep-data", "-y"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Uninstall {
                keep_data: true,
                yes: true
            })
        ));

        assert!(
            Cli::try_parse_from(["phimint", "--session", "s", "--resume"]).is_err(),
            "the session/resume conflict survived the move"
        );
    }

    /// protects: `--verbose`/`-v` selects the full transcript (no display
    /// exceptions) and defaults off. fails_when: the flag stops parsing or
    /// turns on by default. no_claim: what the shell draws from the table
    /// (display_class pins that).
    #[test]
    fn the_verbose_flag_parses_and_defaults_off() {
        let cli = Cli::try_parse_from(["phimint"]).unwrap();
        assert!(!cli.verbose);
        let cli = Cli::try_parse_from(["phimint", "--verbose"]).unwrap();
        assert!(cli.verbose);
        let cli = Cli::try_parse_from(["phimint", "-v"]).unwrap();
        assert!(cli.verbose);
    }

    /// protects: the frame-log instrument trio is off unless asked for —
    /// `--frame-log` defaults to `off` and `on` opts back in. fails_when: the
    /// default flips to `on` (every session pays for the flushbook again) or
    /// the flag stops parsing. no_claim: what the shell does with the value
    /// (main.rs maps `!= "off"` to the trio paths).
    #[test]
    fn the_frame_log_flag_defaults_off_and_opts_in_with_on() {
        let cli = Cli::try_parse_from(["phimint"]).unwrap();
        assert_eq!(cli.frame_log, "off");
        let cli = Cli::try_parse_from(["phimint", "--frame-log", "on"]).unwrap();
        assert_eq!(cli.frame_log, "on");
        let cli = Cli::try_parse_from(["phimint", "--frame-log", "off"]).unwrap();
        assert_eq!(cli.frame_log, "off");
    }

    /// protects: the screen-integrity probe is armed by default — the drift
    /// is rare and hard to reproduce, so a session without it armed cannot
    /// report evidence after the fact; `--screen-probe off` disarms.
    /// fails_when: the default flips back to `off` or the flag stops parsing.
    /// no_claim: what the shell does with the value (main.rs maps `!= "off"`
    /// to `ShellSpec.screen_probe`).
    #[test]
    fn the_screen_probe_flag_defaults_on_and_disarms_with_off() {
        let cli = Cli::try_parse_from(["phimint"]).unwrap();
        assert_eq!(cli.screen_probe, "on");
        let cli = Cli::try_parse_from(["phimint", "--screen-probe", "off"]).unwrap();
        assert_eq!(cli.screen_probe, "off");
        let cli = Cli::try_parse_from(["phimint", "--screen-probe", "on"]).unwrap();
        assert_eq!(cli.screen_probe, "on");
    }

    /// protects: the one-shot-task knobs parse as documented —
    /// `--autonomous` (the wrap-up nudge's blanket off for benchmark / CI /
    /// scripted runs) and `--wrap-up-nudge <N|off>` (the window override,
    /// `0`/`off` = off). fails_when: a bare `--autonomous` demands a value,
    /// a window spelling is accepted unvalidated, or either flag is silently
    /// dropped. no_claim: what the resolved middleware does (wrap_up tests
    /// own the behavior).
    #[test]
    fn the_autonomous_and_wrap_up_nudge_flags_parse() {
        let cli = Cli::try_parse_from(["phimint"]).unwrap();
        assert!(!cli.autonomous);
        assert_eq!(cli.wrap_up_nudge, None);

        let cli = Cli::try_parse_from(["phimint", "--autonomous"]).unwrap();
        assert!(cli.autonomous);
        assert_eq!(cli.wrap_up_nudge, None);

        for (value, want) in [
            ("3", WrapUpWindow::Turns(3)),
            ("off", WrapUpWindow::Off),
            ("0", WrapUpWindow::Off),
        ] {
            let cli = Cli::try_parse_from(["phimint", "--wrap-up-nudge", value]).unwrap();
            assert_eq!(cli.wrap_up_nudge, Some(want), "--wrap-up-nudge {value}");
        }

        assert!(
            Cli::try_parse_from(["phimint", "--wrap-up-nudge", "abc"]).is_err(),
            "a garbage window must fail at parse, not at boot"
        );
    }

    /// protects: `--prompt-style` selects one of the three prompt modes
    /// (`auto` included) and rejects unknown spellings at parse time.
    /// fails_when: the flag is dropped, `auto` is not accepted, or garbage
    /// slips through to boot. no_claim: how the mode resolves a model
    /// (prompt_style tests own the resolver).
    #[test]
    fn the_prompt_style_flag_parses_auto_and_forced_styles() {
        let cli = Cli::try_parse_from(["phimint"]).unwrap();
        assert_eq!(
            cli.prompt_style, None,
            "no flag leaves config/auto in charge"
        );

        for (value, want) in [
            ("auto", PromptStyleMode::Auto),
            ("principle", PromptStyleMode::Principle),
            ("balanced", PromptStyleMode::Balanced),
            (" Balanced ", PromptStyleMode::Balanced),
        ] {
            let cli = Cli::try_parse_from(["phimint", "--prompt-style", value]).unwrap();
            assert_eq!(cli.prompt_style, Some(want), "--prompt-style {value}");
        }

        assert!(
            Cli::try_parse_from(["phimint", "--prompt-style", "fast"]).is_err(),
            "an unknown prompt style must fail at parse, not at boot"
        );
        assert!(
            Cli::try_parse_from(["phimint", "--prompt-style", "scaffold"]).is_err(),
            "the withdrawn scaffold style must fail at parse"
        );
        assert!(
            Cli::try_parse_from(["phimint", "--prompt-style"]).is_err(),
            "the flag takes a value"
        );
    }

    /// protects: the three batch-run switches parse and default off —
    /// `--no-ask-user`, `--red-test-guard` and `--throttle` only change a
    /// run that asks for them, so the interactive default face keeps its
    /// tools and guards exactly as shipped. fails_when: a flag is silently
    /// dropped or defaults on. no_claim: what the run does with them
    /// (faces/build wiring owns that).
    #[test]
    fn the_batch_run_switches_parse_and_default_off() {
        let cli = Cli::try_parse_from(["phimint"]).unwrap();
        assert!(!cli.no_ask_user, "AskUser stays on the default face");
        assert!(!cli.red_test_guard, "the red-test guard stays face-gated");
        assert!(!cli.throttle, "the spiral throttle stays face-gated");

        let cli =
            Cli::try_parse_from(["phimint", "--no-ask-user", "--red-test-guard", "--throttle"])
                .unwrap();
        assert!(cli.no_ask_user);
        assert!(cli.red_test_guard);
        assert!(cli.throttle);
    }

    /// protects: the tool-face selector parses as documented — an embedded
    /// name or a path both arrive as the raw string (the loader
    /// disambiguates), and no flag means the shipped face. fails_when: the
    /// flag demands a value it does not accept or is silently dropped.
    /// no_claim: which profiles exist (faces tests own the loader).
    #[test]
    fn the_profile_flag_parses_a_name_or_a_path() {
        let cli = Cli::try_parse_from(["phimint"]).unwrap();
        assert_eq!(cli.profile, None, "no flag = face-default at load");

        for value in ["face-lite", "faces/mine.json", "./face-lite"] {
            let cli = Cli::try_parse_from(["phimint", "--profile", value]).unwrap();
            assert_eq!(cli.profile.as_deref(), Some(value), "--profile {value}");
        }

        assert!(
            Cli::try_parse_from(["phimint", "--profile"]).is_err(),
            "the flag takes a value"
        );
    }

    /// protects: the headless flag surface parses as documented — `--headless`
    /// defaults off (the TUI), `--prompt-file` / `--output-json` / `--timeout`
    /// arrive raw, and `--max-turns` takes a number. fails_when: a flag is
    /// silently dropped, a value is unvalidated, or headless defaults on.
    /// no_claim: what the headless runner does with the values (the e2e test
    /// owns that).
    #[test]
    fn the_headless_flags_parse_and_default_off() {
        let cli = Cli::try_parse_from(["phimint"]).unwrap();
        assert!(!cli.headless);
        assert_eq!(cli.prompt_file, None);
        assert_eq!(cli.output_json, None);
        assert_eq!(cli.max_turns, None);
        assert_eq!(cli.timeout, None);

        let cli = Cli::try_parse_from([
            "phimint",
            "--headless",
            "--prompt-file",
            "task.md",
            "--output-json",
            "out.json",
            "--max-turns",
            "300",
            "--timeout",
            "3600",
        ])
        .unwrap();
        assert!(cli.headless);
        assert_eq!(
            cli.prompt_file.as_deref(),
            Some(std::path::Path::new("task.md"))
        );
        assert_eq!(
            cli.output_json.as_deref(),
            Some(std::path::Path::new("out.json"))
        );
        assert_eq!(cli.max_turns, Some(300));
        assert_eq!(cli.timeout, Some(3600));

        assert!(
            Cli::try_parse_from(["phimint", "--max-turns", "abc"]).is_err(),
            "a garbage turn cap must fail at parse"
        );
    }
}
