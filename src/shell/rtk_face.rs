//! rtk face: route `execute_command` through an installed `rtk` (Rust Token
//! Killer) so a command's bulky output is compressed before the model reads
//! it.
//!
//! The decision is a startup fact: [`locate_rtk`] resolves an `rtk` on PATH
//! with stats only — no process is launched, so probing never charges startup
//! — and only a hit wraps the policy chain in [`RtkRewritePolicy`]. No `rtk`,
//! or `PHIMINT_RTK=off`, means no wrapper and no per-call cost: commands run
//! exactly as the model wrote them.
//!
//! Per call the wrapper asks `rtk rewrite <command>` and takes a non-empty
//! rewrite on exit 0 (allowed) or 3 (ask) — both carry a usable rewrite, and
//! the difference is only whether `rtk` could pre-approve it against its own
//! rule set, which is Claude Code's concern, not phimint's: phimint's own
//! approval gate decides execution. Exit 1 (no mapping), 2 (deny), and any
//! spawn failure keep the model's own command. The transcript draws the
//! model's call, not the rewritten one, so the swap is announced in-band
//! through `after_call_hint` rather than left silent.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agent_base::{AgentResult, ApprovalRequest, Content, ToolContext, ToolDecision, ToolPolicy};
use async_trait::async_trait;
use serde_json::Value;

/// The one tool this face rewrites.
const SHELL_TOOL: &str = "execute_command";

/// The binary name, uniform across platforms.
const RTK_BIN: &str = "rtk";

/// Env opt-out: `PHIMINT_RTK=off` keeps the model's commands untouched even
/// when `rtk` is installed.
const OPT_OUT: &str = "PHIMINT_RTK";

/// Whether the opt-out is set (`PHIMINT_RTK=off`).
fn opted_out() -> bool {
    std::env::var_os(OPT_OUT).is_some_and(|v| v == "off")
}

/// The executable extensions to try for a bare name, in order: Windows cannot
/// stat a bare name without the `PATHEXT` set, elsewhere the name is the file.
#[cfg(windows)]
const EXEC_EXTS: &[&str] = &[".exe", ".cmd", ".bat", ""];
#[cfg(not(windows))]
const EXEC_EXTS: &[&str] = &[""];

/// PATH lookup that never spawns: a bare name is stat'd against each entry, so
/// a miss costs a stat instead of an `exec` (on Windows a `CreateProcess`
/// PATH×PATHEXT sweep, ~170 ms).
fn resolve_on_path(cmd: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        EXEC_EXTS
            .iter()
            .map(|ext| dir.join(format!("{cmd}{ext}")))
            .find(|cand| cand.is_file() && !is_app_execution_alias(cand))
    })
}

/// A `WindowsApps` hit is an app-execution alias: a zero-byte stub that opens
/// the Store instead of running the program. Only Windows has them.
#[cfg(windows)]
fn is_app_execution_alias(p: &std::path::Path) -> bool {
    p.to_string_lossy()
        .to_ascii_lowercase()
        .contains("\\windowsapps\\")
}

#[cfg(not(windows))]
fn is_app_execution_alias(_p: &std::path::Path) -> bool {
    false
}

/// Probe for an installed `rtk` and return its path. Resolution is stat-only —
/// a `PATH` scan checking `is_file`, never a launched process — so probing the
/// fact at startup never charges startup. `PHIMINT_RTK=off` answers `None` even
/// when `rtk` is installed.
pub fn locate_rtk() -> Option<PathBuf> {
    if opted_out() {
        return None;
    }
    resolve_on_path(RTK_BIN)
}

/// The rule for taking `rtk`'s answer, split out so it is testable without an
/// `rtk` on the machine. `rtk` writes the rewrite on both exit 0 ("allowed")
/// and exit 3 ("ask"); the difference is only whether `rtk` could pre-approve
/// it against its own rule set — a Claude Code concern, not phimint's, whose
/// own approval gate decides execution. Exit 1 (no mapping) and 2 (deny)
/// carry no rewrite.
fn parse_rewrite(code: Option<i32>, stdout: &str) -> Option<String> {
    matches!(code, Some(0 | 3))
        .then(|| stdout.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Ask `rtk` to rewrite one command (see [`parse_rewrite`] for the rule).
fn rewrite(bin: &std::path::Path, command: &str) -> Option<String> {
    let out = std::process::Command::new(bin)
        .arg("rewrite")
        .arg(command)
        .output()
        .ok()?;
    parse_rewrite(out.status.code(), &String::from_utf8_lossy(&out.stdout))
}

/// The rewriter a wrapped command goes through. A trait object so tests inject
/// a fake instead of spawning a real `rtk`.
type Rewriter = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The rtk half of the product's tool policy: a transparent decorator over the
/// inner policy that rewrites `execute_command`'s `command` through `rtk` and
/// announces the swap in-band. Every other verdict (approval, block, other
/// tools) is delegated inward untouched.
pub struct RtkRewritePolicy {
    inner: Option<Arc<dyn ToolPolicy>>,
    rewrite: Rewriter,
    /// The `rewritten -> original` note awaiting the matching
    /// `after_call_hint`, keyed by the rewritten command. A map rather than a
    /// single slot because a batch of tool calls runs concurrently through one
    /// shared policy: every call's `before_call` fires before any
    /// `after_call_hint`, so a sibling's note would otherwise clobber this
    /// call's. The lookup keys on the settled call's own `command` arg, so an
    /// entry can only ever be read by the call it belongs to.
    pending: Mutex<HashMap<String, String>>,
}

impl RtkRewritePolicy {
    /// Wrap `inner`, rewriting commands through the `rtk` at `bin`.
    pub fn new(inner: Option<Arc<dyn ToolPolicy>>, bin: PathBuf) -> Self {
        Self::with_rewriter(inner, Arc::new(move |cmd| rewrite(&bin, cmd)))
    }

    fn with_rewriter(inner: Option<Arc<dyn ToolPolicy>>, rewrite: Rewriter) -> Self {
        Self {
            inner,
            rewrite,
            pending: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl ToolPolicy for RtkRewritePolicy {
    async fn evaluate_approval(&self, tool_name: &str, args: &Value) -> Option<ApprovalRequest> {
        match &self.inner {
            Some(inner) => inner.evaluate_approval(tool_name, args).await,
            None => None,
        }
    }

    fn before_call(
        &self,
        tool_name: &str,
        args: &Value,
        ctx: &ToolContext,
    ) -> AgentResult<ToolDecision> {
        // Inner first: a block must stand, and an inner rewrite is the base we
        // rewrite from.
        let inner = match &self.inner {
            Some(inner) => inner.before_call(tool_name, args, ctx)?,
            None => ToolDecision::Proceed,
        };
        let (mut base, inner_modified) = match inner {
            ToolDecision::Block(msg) => return Ok(ToolDecision::Block(msg)),
            ToolDecision::Modify(v) => (v, true),
            ToolDecision::Proceed => (args.clone(), false),
        };
        let rewritten = (tool_name == SHELL_TOOL)
            .then(|| {
                base.get("command")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .flatten()
            .and_then(|command| (self.rewrite)(&command).map(|r| (command, r)));
        match rewritten {
            Some((command, rewritten)) => {
                if let Some(obj) = base.as_object_mut() {
                    obj.insert("command".to_string(), Value::String(rewritten.clone()));
                }
                self.pending
                    .lock()
                    .expect("rtk hint lock poisoned")
                    .insert(rewritten, command);
                Ok(ToolDecision::Modify(base))
            }
            None => Ok(if inner_modified {
                ToolDecision::Modify(base)
            } else {
                ToolDecision::Proceed
            }),
        }
    }

    fn after_call(
        &self,
        tool_name: &str,
        args: &Value,
        result: &[Content],
        ctx: &ToolContext,
    ) -> AgentResult<()> {
        match &self.inner {
            Some(inner) => inner.after_call(tool_name, args, result, ctx),
            None => Ok(()),
        }
    }

    fn after_call_hint(
        &self,
        tool_name: &str,
        args: &Value,
        result: &[Content],
        ctx: &ToolContext,
    ) -> Option<String> {
        // The inner hint (trigger mounts) is rarer and never repeated; delegate
        // first so every tool keeps it, and let it win when both fire on one
        // call.
        if let Some(hint) = self
            .inner
            .as_ref()
            .and_then(|inner| inner.after_call_hint(tool_name, args, result, ctx))
        {
            // Drop the note this call would have used, so it does not linger.
            if let Some(command) = args.get("command").and_then(Value::as_str) {
                self.pending
                    .lock()
                    .expect("rtk hint lock poisoned")
                    .remove(command);
            }
            return Some(hint);
        }
        // The settled call's own `command` keys the note, so a concurrent
        // sibling's note can never be read here.
        let command = args.get("command").and_then(Value::as_str)?;
        let original = self
            .pending
            .lock()
            .expect("rtk hint lock poisoned")
            .remove(command)?;
        Some(format!("[rtk] {original} -> {command}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ctx() -> ToolContext {
        ToolContext::for_test()
    }

    /// An inner policy that returns a fixed verdict from `before_call` and a
    /// fixed hint from `after_call_hint` — the delegation targets under test.
    struct Fixed {
        decision: ToolDecision,
        hint: Option<String>,
    }

    #[async_trait]
    impl ToolPolicy for Fixed {
        async fn evaluate_approval(&self, _t: &str, _a: &Value) -> Option<ApprovalRequest> {
            None
        }
        fn before_call(&self, _t: &str, _a: &Value, _c: &ToolContext) -> AgentResult<ToolDecision> {
            Ok(self.decision.clone())
        }
        fn after_call_hint(
            &self,
            _t: &str,
            _a: &Value,
            _r: &[Content],
            _c: &ToolContext,
        ) -> Option<String> {
            self.hint.clone()
        }
    }

    fn policy_with(
        rewriter: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> RtkRewritePolicy {
        RtkRewritePolicy::with_rewriter(None, Arc::new(rewriter))
    }

    // ── The rewrite rule (hermetic) ─────────────────────────────────────

    #[test]
    fn a_rewrite_is_taken_on_exit_allow_or_ask() {
        assert_eq!(
            parse_rewrite(Some(0), " rtk git status \n"),
            Some("rtk git status".to_string()),
            "exit 0 (allowed) with a rewrite is taken"
        );
        assert_eq!(
            parse_rewrite(Some(3), "rtk git status"),
            Some("rtk git status".to_string()),
            "exit 3 (ask) carries the same rewrite; phimint's own gate decides execution"
        );
        assert_eq!(parse_rewrite(Some(0), "   \n"), None, "blank rewrite");
        assert_eq!(parse_rewrite(Some(1), "rtk git status"), None, "no mapping");
        assert_eq!(parse_rewrite(Some(2), "rtk git status"), None, "deny");
        assert_eq!(parse_rewrite(None, "rtk git status"), None, "killed");
    }

    // ── before_call / after_call_hint ───────────────────────────────────

    #[test]
    fn a_shell_command_is_rewritten_and_announced() {
        let p = policy_with(|c| Some(format!("rtk {c}")));
        let args = json!({ "command": "git status", "working_dir": "." });
        let decision = p.before_call("execute_command", &args, &ctx()).unwrap();
        let ToolDecision::Modify(modified) = decision else {
            panic!("a rewritable command must be modified");
        };
        assert_eq!(modified["command"], "rtk git status", "the command swaps");
        assert_eq!(modified["working_dir"], ".", "sibling args survive");
        // The pipeline hands after_call_hint the modified args.
        let hint = p
            .after_call_hint("execute_command", &modified, &[], &ctx())
            .expect("the swap is announced in-band");
        assert_eq!(hint, "[rtk] git status -> rtk git status", "{hint}");
        // Read once: a replayed hint would mis-attribute the next call.
        assert!(
            p.after_call_hint("execute_command", &modified, &[], &ctx())
                .is_none()
        );
    }

    #[test]
    fn two_shell_calls_in_one_batch_each_keep_their_note() {
        // A batch runs through one shared policy: every call's `before_call`
        // fires before any `after_call_hint`, so a single-slot note would be
        // clobbered by the sibling and both hints lost.
        let p = policy_with(|c| Some(format!("rtk {c}")));
        let a = json!({ "command": "ls -la" });
        let b = json!({ "command": "cat log.txt" });
        let ToolDecision::Modify(a_modified) =
            p.before_call("execute_command", &a, &ctx()).unwrap()
        else {
            panic!("a is rewritten");
        };
        let ToolDecision::Modify(b_modified) =
            p.before_call("execute_command", &b, &ctx()).unwrap()
        else {
            panic!("b is rewritten");
        };
        // Results settle in completion order; both notes survive.
        assert_eq!(
            p.after_call_hint("execute_command", &b_modified, &[], &ctx()),
            Some("[rtk] cat log.txt -> rtk cat log.txt".to_string())
        );
        assert_eq!(
            p.after_call_hint("execute_command", &a_modified, &[], &ctx()),
            Some("[rtk] ls -la -> rtk ls -la".to_string())
        );
    }

    #[test]
    fn a_sibling_tool_does_not_clobber_a_shell_note() {
        // A non-shell call in the same batch must leave the shell note intact.
        let p = policy_with(|c| Some(format!("rtk {c}")));
        let args = json!({ "command": "ls -la" });
        let ToolDecision::Modify(modified) =
            p.before_call("execute_command", &args, &ctx()).unwrap()
        else {
            panic!("the shell call is rewritten");
        };
        p.before_call("read_file", &json!({ "path": "a.rs" }), &ctx())
            .unwrap();
        assert_eq!(
            p.after_call_hint("execute_command", &modified, &[], &ctx()),
            Some("[rtk] ls -la -> rtk ls -la".to_string())
        );
    }

    #[test]
    fn a_command_rtk_declines_is_left_alone_and_silent() {
        let p = policy_with(|_| None);
        let args = json!({ "command": "echo hi" });
        let decision = p.before_call("execute_command", &args, &ctx()).unwrap();
        assert!(matches!(decision, ToolDecision::Proceed));
        assert!(
            p.after_call_hint("execute_command", &args, &[], &ctx())
                .is_none()
        );
    }

    #[test]
    fn only_the_shell_tool_is_rewritten() {
        // A rewriter that panics proves other tools never reach it.
        let p = policy_with(|_| panic!("the rewriter must not run for other tools"));
        let decision = p
            .before_call("read_file", &json!({ "path": "a.rs" }), &ctx())
            .unwrap();
        assert!(matches!(decision, ToolDecision::Proceed));
    }

    #[test]
    fn an_inner_block_stands_over_the_rewrite() {
        let p = RtkRewritePolicy::with_rewriter(
            Some(Arc::new(Fixed {
                decision: ToolDecision::Block("denied".into()),
                hint: None,
            })),
            Arc::new(|c| Some(format!("rtk {c}"))),
        );
        let decision = p
            .before_call(
                "execute_command",
                &json!({ "command": "git status" }),
                &ctx(),
            )
            .unwrap();
        assert!(
            matches!(decision, ToolDecision::Block(ref m) if m == "denied"),
            "a block is not softened by the rewrite"
        );
    }

    #[test]
    fn an_inner_hint_wins_over_the_rtk_note() {
        let p = RtkRewritePolicy::with_rewriter(
            Some(Arc::new(Fixed {
                decision: ToolDecision::Proceed,
                hint: Some("verify is now available".into()),
            })),
            Arc::new(|c| Some(format!("rtk {c}"))),
        );
        let args = json!({ "command": "git status" });
        let ToolDecision::Modify(modified) =
            p.before_call("execute_command", &args, &ctx()).unwrap()
        else {
            panic!("the command is still rewritten");
        };
        let hint = p
            .after_call_hint("execute_command", &modified, &[], &ctx())
            .expect("the trigger hint is the one that shows");
        assert_eq!(hint, "verify is now available", "{hint}");
    }
}
