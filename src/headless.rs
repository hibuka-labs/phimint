//! Headless mode: one non-interactive turn, a result JSON, exit.
//!
//! `--headless` skips the TUI — the terminal, the event pump, the composer —
//! and runs the same engine the TUI drives. The tool face, approval gate,
//! profile and context rotation all come from [`crate::agent::build_with_code_exec`];
//! only the presentation layer is absent.
//!
//! The run loop and the per-turn bookkeeping (`turn_NNN.jsonl`,
//! `messages.jsonl`, `session_metrics.json`) live in `phi-agent-tui`'s
//! headless runner (`phi_agent_tui::run_headless`), next to the TUI's own
//! turn runner — one implementation of the bookkeeping for both paths. This
//! module owns the product surface: where the prompt comes from, where the
//! result JSON goes, and how the CLI refuses an interactive-only flag.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use phi_agent::{PhiAgent, SessionContext, SessionId};

use crate::cli::Cli;

/// Refuse flag combinations that cannot work without a human at the terminal.
///
/// Called before the agent is built so a bad invocation fails fast instead of
/// spending a whole turn. `--approval ask` is the one that matters: in ask
/// mode the gate parks every risky call on a queue nobody drains, which the
/// engine surfaces as a silent `Cancelled` — a clear startup error is the
/// honest version of that.
pub fn validate_cli(cli: &Cli) -> Result<()> {
    if !cli.headless {
        return Ok(());
    }
    if cli.approval == "ask" {
        bail!(
            "--headless cannot use --approval ask: there is no one at the terminal to answer prompts (use --approval auto or deny)"
        );
    }
    if cli.prompt_file.is_none() {
        bail!("--headless requires --prompt-file PATH (use `-` to read the prompt from stdin)");
    }
    if cli.resume {
        bail!("--headless cannot use --resume: the resume picker needs a terminal");
    }
    Ok(())
}

/// Read the prompt from `--prompt-file` (or stdin when the path is `-`).
pub fn read_prompt(cli: &Cli) -> Result<String> {
    let path = cli
        .prompt_file
        .as_deref()
        .context("--headless requires --prompt-file PATH")?;
    let prompt = if path == Path::new("-") {
        let mut buf = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)
            .context("failed to read prompt from stdin")?;
        buf
    } else {
        std::fs::read_to_string(path)
            .with_context(|| format!("failed to read prompt file {}", path.display()))?
    };
    if prompt.trim().is_empty() {
        bail!("prompt is empty");
    }
    Ok(prompt)
}

/// Run one headless turn and write the result JSON.
pub async fn run(
    agent: Arc<PhiAgent>,
    cli: &Cli,
    session_ctx: &SessionContext,
    session: SessionId,
) -> Result<()> {
    let prompt = read_prompt(cli)?;
    let timeout = cli.timeout.map(std::time::Duration::from_secs);

    let outcome =
        phi_agent_tui::run_headless(agent, session, session_ctx, "Phimint", &prompt, timeout).await;

    let json = outcome_json(&outcome);
    match cli.output_json.as_deref() {
        Some(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
            std::fs::write(path, &json)
                .with_context(|| format!("failed to write {}", path.display()))?;
        }
        None => println!("{json}"),
    }
    Ok(())
}

fn outcome_json(outcome: &phi_agent_tui::HeadlessOutcome) -> String {
    let value = serde_json::json!({
        "finish_reason": outcome.finish_reason.as_str(),
        "timed_out": outcome.timed_out,
        "duration_s": outcome.duration_s,
        "session_dir": outcome.session_dir.display().to_string(),
        "turns": outcome.turns,
        "usage": {
            "input_tokens": outcome.input_tokens,
            "output_tokens": outcome.output_tokens,
            "thinking_tokens": outcome.thinking_tokens,
            "tool_calls": outcome.tool_calls,
        },
        "error": outcome.error,
    });
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn cli(args: &[&str]) -> Cli {
        Cli::try_parse_from(std::iter::once("phimint").chain(args.iter().copied())).unwrap()
    }

    /// protects: `--headless` without a prompt file fails at validation, not
    /// after a wasted turn. fails_when: the check is dropped or only runs at
    /// runtime.
    #[test]
    fn headless_requires_a_prompt_file() {
        let err = validate_cli(&cli(&["--headless"])).unwrap_err();
        assert!(err.to_string().contains("--prompt-file"), "{err}");
        assert!(validate_cli(&cli(&["--headless", "--prompt-file", "x"])).is_ok());
    }

    /// protects: `--approval ask` is refused in headless mode (it would park
    /// on a queue nobody drains and surface as a silent cancel). fails_when:
    /// ask is accepted and the run dies mid-turn as `Cancelled`.
    #[test]
    fn headless_refuses_approval_ask() {
        let err = validate_cli(&cli(&[
            "--headless",
            "--prompt-file",
            "x",
            "--approval",
            "ask",
        ]))
        .unwrap_err();
        assert!(err.to_string().contains("--approval ask"), "{err}");
        for mode in ["auto", "deny"] {
            assert!(
                validate_cli(&cli(&[
                    "--headless",
                    "--prompt-file",
                    "x",
                    "--approval",
                    mode
                ]))
                .is_ok(),
                "--approval {mode} is allowed in headless mode"
            );
        }
    }

    /// protects: non-headless invocations are untouched — validation never
    /// rejects the TUI's own flags. fails_when: the checks run outside
    /// `--headless`.
    #[test]
    fn tui_invocations_are_not_affected() {
        assert!(validate_cli(&cli(&["--approval", "ask"])).is_ok());
        assert!(validate_cli(&cli(&[])).is_ok());
    }

    #[test]
    fn read_prompt_reads_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("task.md");
        std::fs::write(&path, "do the thing").unwrap();
        let c = cli(&["--headless", "--prompt-file", path.to_str().unwrap()]);
        assert_eq!(read_prompt(&c).unwrap(), "do the thing");
    }

    #[test]
    fn read_prompt_rejects_an_empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("task.md");
        std::fs::write(&path, "   \n").unwrap();
        let c = cli(&["--headless", "--prompt-file", path.to_str().unwrap()]);
        let err = read_prompt(&c).unwrap_err();
        assert!(err.to_string().contains("empty"), "{err}");
    }
}
