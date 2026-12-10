//! `phimint <subcommand>` runners — the print/exit glue between clap's parsed
//! argv and the modules that own the semantics (`ops::uninstall`,
//! `model::config_cmd`). `main` dispatches to these and nothing else: the
//! binary is a thin shell over the lib (src/lib.rs), and these runners live
//! here so that shell stays under the 1000-line rule.

use anyhow::Result;

use crate::cli::ConfigAction;
use crate::model::config_cmd;

/// `phimint uninstall` — remove the binary and the data it left behind.
///
/// The binary is always handed to whoever owns it: brew/npm/cargo run their own
/// uninstall, a standalone install deletes its own file. The two things no
/// package manager can see — the `~/.phimint/` tree and the Windows user-PATH
/// entry `install.ps1` added — are cleaned up here.
pub fn run_uninstall_command(keep_data: bool, yes: bool) -> Result<()> {
    use super::uninstall;

    let plan = uninstall::plan(!keep_data)?;
    print!("{}", plan.describe());
    uninstall::run(&plan, yes)
}

/// `phimint init` — write the config skeleton where the loader would read it
/// (the installer calls this with `--if-missing`). The command semantics live
/// in `model::config_cmd`; this is the print/exit glue.
pub fn run_init_command(config_flag: Option<&str>, if_missing: bool) -> Result<()> {
    let target = config_cmd::command_target(config_flag);
    emit(config_cmd::init(&target, if_missing))
}

/// `phimint config show|set` — inspect or edit the config without the TUI.
/// `show` resolves the key source exactly like a session would (the env
/// override is named in the report) so the report never lies about what runs.
pub fn run_config_command(config_flag: Option<&str>, action: Option<ConfigAction>) -> Result<()> {
    let target = config_cmd::command_target(config_flag);
    let env_key = std::env::var("PHIMINT_API_KEY").ok();
    let out = match action.unwrap_or(ConfigAction::Show) {
        ConfigAction::Show => config_cmd::show(&target, env_key.as_deref()),
        ConfigAction::Set { key, value } => {
            // An api_key on argv lands in shell history and process listings;
            // `-` switches the secret to stdin. The bool reports which happened
            // so `set` can name the leak only when there is one.
            match secret_value(&key, value) {
                Ok((value, on_argv)) => {
                    config_cmd::set(&target, &key, &value, env_key.as_deref(), on_argv)
                }
                Err(msg) => Err(msg),
            }
        }
    };
    emit(out)
}

/// The value for `config set`, with `-` on a secret meaning "read stdin".
/// Returns the value and whether it really rode in on the command line.
fn secret_value(key: &str, value: String) -> std::result::Result<(String, bool), String> {
    if key == "api_key" && value == "-" {
        use std::io::Read as _;
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("cannot read the key from stdin: {e}"))?;
        return Ok((buf.trim().to_string(), false));
    }
    Ok((value, true))
}

/// `phimint completion <shell>` — print the completion script for one shell.
///
/// The script comes from the same clap command tree the binary parses
/// (`Cli::command()`), so the completions are the CLI: a subcommand added
/// tomorrow completes tomorrow. Nothing is written to disk — the user
/// decides where the script lives (`source <(phimint completion zsh)`,
/// or an install line their shell owns).
pub fn run_completion_command(shell: clap_complete::Shell) -> Result<()> {
    use clap::CommandFactory as _;

    let mut cmd = crate::cli::Cli::command();
    // The binary is invoked under whatever name the user installed it as;
    // the script must complete that name, not the crate's.
    cmd.set_bin_name("phimint");
    clap_complete::generate(shell, &mut cmd, "phimint", &mut std::io::stdout());
    Ok(())
}

/// Print a command message (an empty one stays silent — `init --if-missing`
/// on a configured machine has nothing to say) or fail with the message.
fn emit(out: std::result::Result<String, String>) -> Result<()> {
    match out {
        Ok(msg) if msg.is_empty() => Ok(()),
        Ok(msg) => {
            println!("{msg}");
            Ok(())
        }
        Err(msg) => Err(anyhow::anyhow!("{msg}")),
    }
}

/// The first-run / load-failure exit: print the message and leave non-zero,
/// so a script (CI, the installer) can tell "not configured" from "done".
pub fn stop_with(msg: String) -> ! {
    eprintln!("{msg}");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Commands};
    use clap::Parser as _;

    /// protects: only an api_key's `-` flips to the stdin route - a literal
    /// `-` for another member is just a value, and any other api_key value
    /// stays the argv value it is (the caller reports the leak).
    /// fails_when: every `-` swallows stdin, or a plain key value is routed
    /// to stdin. no_claim: the stdin read itself.
    #[test]
    fn only_an_api_key_dash_routes_to_stdin() {
        assert!(secret_value("api_key", "sk-x".to_string()).unwrap().1);
        let (value, on_argv) = secret_value("base_url", "-".to_string()).unwrap();
        assert_eq!(value, "-", "a dash is just a value here");
        assert!(on_argv);
    }

    /// protects: `completion <shell>` parses for every shell clap_complete
    /// knows, and an unknown shell never parses.
    /// fails_when: a shell name is rejected, or a typo'd shell slips
    /// through to clap_complete's runtime error.
    /// no_claim: what the script contains (the emit test below).
    #[test]
    fn the_completion_subcommand_parses_for_every_supported_shell() {
        for shell in ["bash", "zsh", "fish", "elvish", "powershell"] {
            let cli = Cli::try_parse_from(["phimint", "completion", shell])
                .unwrap_or_else(|e| panic!("`completion {shell}` must parse: {e}"));
            assert!(matches!(cli.command, Some(Commands::Completion { .. })));
        }

        assert!(
            Cli::try_parse_from(["phimint", "completion", "tcsh"]).is_err(),
            "an unsupported shell never parses"
        );
        assert!(
            Cli::try_parse_from(["phimint", "completion"]).is_err(),
            "the shell is required"
        );
    }

    /// protects: the generated script is non-empty and names the binary for
    /// every shell — a user who runs `source <(phimint completion zsh)` gets
    /// a script that actually completes `phimint`.
    /// fails_when: a shell yields an empty script, or the script completes
    /// some other command name.
    /// no_claim: that the script's completions match the CLI (clap renders
    /// them from the same command tree by construction).
    #[test]
    fn every_shell_yields_a_non_empty_script_naming_phimint() {
        use clap::CommandFactory as _;

        for shell in [
            clap_complete::Shell::Bash,
            clap_complete::Shell::Zsh,
            clap_complete::Shell::Fish,
            clap_complete::Shell::Elvish,
            clap_complete::Shell::PowerShell,
        ] {
            let mut cmd = Cli::command();
            cmd.set_bin_name("phimint");
            let mut buf: Vec<u8> = Vec::new();
            clap_complete::generate(shell, &mut cmd, "phimint", &mut buf);

            let script = String::from_utf8(buf).expect("a completion script is UTF-8");
            assert!(
                !script.trim().is_empty(),
                "{shell} produced an empty completion script"
            );
            assert!(
                script.contains("phimint"),
                "{shell} produced a script that does not complete phimint"
            );
        }
    }
}
