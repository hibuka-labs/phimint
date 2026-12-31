//! Evaluation guard policy (`--eval-guard` / `PHIMINT_EVAL_GUARD`): closes the
//! Shell / Cell / browser routes to the benchmark's answer hosts while the
//! guard is on.
//!
//! The prompt rule ("do not fetch the upstream answer") is a soft nudge and
//! the `WebFetch` host blocklist only covers one tool. A `Shell` call can
//! still run `curl github.com/...`, `git fetch`, or `gh pr view`, and a `Cell`
//! call can `urllib.request.urlopen("https://github.com/...")` — the exact
//! shape of the TianxiCode revert. This policy answers those calls with
//! `ToolDecision::Block` before they execute, and blocks the browser family
//! outright.
//!
//! Installed only when the flag is on (see `install_tool_policy`), so the
//! default run pays nothing. Static text matching is a deterrent, not a wall
//! (a base64-encoded URL or an obfuscated script slips past it); the hard
//! guarantee is container-level network isolation.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use agent_base::tool::{ToolContext, ToolDecision, ToolPolicy};
use agent_base::{AgentResult, ApprovalRequest};

/// Git subcommands that talk to a remote. Local history commands (`status`,
/// `diff`, `log`, `apply`, `commit`, ...) stay allowed — the task needs them.
const REMOTE_GIT_SUBCOMMANDS: &[&str] = &["fetch", "pull", "clone", "push", "ls-remote"];

/// GitHub CLI binaries (`gh pr view`, `gh api`, `gh issue view`, ...).
const GH_CLI_BINARIES: &[&str] = &["gh"];

/// The message shown to the model when a call is refused.
fn refusal(what: &str) -> String {
    format!(
        "Refused (evaluation guard): {what} is disabled in this evaluation run. \
         Solve the task from the problem statement and the repository checkout only."
    )
}

/// Collapse `text` to lowercase tokens: shell/JSON punctuation becomes a
/// space so `["git","fetch"]` and `git fetch` share a shape.
fn tokens(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\'' | '`' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '='
                )
        })
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Does `lower` (already lowercase) mention `host` as a host — at the start,
/// after a separator, or as a subdomain (`api.github.com`), but not as a
/// substring of an unrelated word (`myhf.com`)?
fn mentions_host(lower: &str, host: &str) -> bool {
    let mut from = 0;
    while let Some(i) = lower[from..].find(host) {
        let start = from + i;
        let end = start + host.len();
        let prev_ok = lower[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        let next_ok = lower[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if prev_ok && next_ok {
            return true;
        }
        from = end;
    }
    false
}

/// True when the tokens invoke `git` with a remote-talking subcommand,
/// including `git remote add/set-url/update` and path-qualified binaries
/// (`/usr/bin/git fetch`).
fn runs_remote_git(toks: &[String]) -> bool {
    let is_binary = |t: &str, name: &str| t == name || t.ends_with(&format!("/{name}"));
    for i in 0..toks.len() {
        if !is_binary(&toks[i], "git") {
            continue;
        }
        let Some(sub) = toks.get(i + 1).map(String::as_str) else {
            continue;
        };
        if REMOTE_GIT_SUBCOMMANDS.contains(&sub) {
            return true;
        }
        if sub == "remote"
            && let Some(action) = toks.get(i + 2).map(String::as_str)
            && matches!(action, "add" | "set-url" | "update" | "prune")
        {
            return true;
        }
    }
    false
}

/// True when the tokens run the GitHub CLI.
fn runs_gh_cli(toks: &[String]) -> bool {
    toks.iter().any(|t| {
        GH_CLI_BINARIES
            .iter()
            .any(|b| t == b || t.ends_with(&format!("/{b}")))
    })
}

/// The policy verdict for one proposed call: `Some(reason)` blocks it.
///
/// Inspects only the tools that can reach the network on their own: `Shell`
/// (its `command`), `Cell` (its whole argument object — the cells carry
/// `code`), and the `browser_*` family (blocked outright). Every other tool
/// passes through untouched.
pub fn eval_guard_block(tool_name: &str, args: &Value) -> Option<String> {
    if tool_name.starts_with("browser_") {
        return Some(refusal(&format!("the browser tool `{tool_name}`")));
    }
    let text = match tool_name {
        "Shell" | "terminal" => args.get("command").and_then(Value::as_str)?.to_string(),
        "Cell" | "code_cell" => args.to_string(),
        _ => return None,
    };
    let lower = text.to_ascii_lowercase();
    if let Some(host) = crate::tools::web_fetch::EVAL_BLOCKED_HOSTS
        .iter()
        .find(|h| mentions_host(&lower, h))
    {
        return Some(refusal(&format!("access to `{host}`")));
    }
    let toks = tokens(&text);
    if runs_remote_git(&toks) {
        return Some(refusal("remote `git` (fetch/pull/clone/push/ls-remote)"));
    }
    if runs_gh_cli(&toks) {
        return Some(refusal("the GitHub CLI (`gh`)"));
    }
    None
}

pub struct EvalGuardPolicy {
    inner: Option<Arc<dyn ToolPolicy>>,
}

impl EvalGuardPolicy {
    pub fn new(inner: Option<Arc<dyn ToolPolicy>>) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl ToolPolicy for EvalGuardPolicy {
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
        if let Some(reason) = eval_guard_block(tool_name, args) {
            return Ok(ToolDecision::Block(reason));
        }
        match &self.inner {
            Some(inner) => inner.before_call(tool_name, args, ctx),
            None => Ok(ToolDecision::Proceed),
        }
    }

    fn after_call(
        &self,
        tool_name: &str,
        args: &Value,
        result: &[agent_base::tool::Content],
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
        result: &[agent_base::tool::Content],
        ctx: &ToolContext,
    ) -> Option<String> {
        self.inner
            .as_ref()
            .and_then(|inner| inner.after_call_hint(tool_name, args, result, ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// protects: the evaluation guard's Shell/Cell/browser gate — the
    /// benchmark's answer hosts and remote-git/GitHub-CLI calls are refused
    /// on the routes `WebFetch` does not see, while ordinary local work
    /// (git diff, pypi installs, plain code) passes untouched. fails_when=an
    /// answer host slips through Shell/Cell, a browser tool passes, or local
    /// work gets refused.
    #[test]
    fn blocks_answer_hosts_and_remote_git_but_not_local_work() {
        for (tool, args) in [
            (
                "Shell",
                json!({"command": "curl -s https://github.com/psf/requests/pull/123"}),
            ),
            (
                "Shell",
                json!({"command": "wget https://raw.githubusercontent.com/psf/requests/main/x.py"}),
            ),
            (
                "Shell",
                json!({"command": "git fetch origin pull/123/head"}),
            ),
            (
                "Shell",
                json!({"command": "git clone https://github.com/psf/requests"}),
            ),
            (
                "Shell",
                json!({"command": "git -C /repo remote add up git@github.com:psf/requests.git"}),
            ),
            ("Shell", json!({"command": "gh pr view 123"})),
            (
                "Shell",
                json!({"command": "python -c \"import urllib.request; urllib.request.urlopen('https://huggingface.co/datasets/SWE-bench-Live/SWE-bench-Live')\""}),
            ),
            (
                "Shell",
                json!({"command": "curl https://web.archive.org/web/2026/https://github.com/x"}),
            ),
            ("Shell", json!({"command": "curl https://GITHUB.com/x"})),
            ("terminal", json!({"command": "git fetch"})),
            (
                "Cell",
                json!({"cells": [{"purpose": "fetch", "code": "import urllib.request\nu=urllib.request.urlopen('https://api.github.com/repos/x/y/pulls/1')"}]}),
            ),
            (
                "Cell",
                json!({"cells": [{"purpose": "run", "code": "import subprocess\nsubprocess.run(['git','fetch','origin'])"}]}),
            ),
            ("browser_navigate", json!({"url": "https://example.com"})),
            ("browser_evaluate", json!({"code": "1+1"})),
        ] {
            assert!(
                eval_guard_block(tool, &args).is_some(),
                "must block {tool}: {args}"
            );
        }
        for (tool, args) in [
            ("Shell", json!({"command": "git diff --stat"})),
            ("Shell", json!({"command": "git status && git log -3"})),
            ("Shell", json!({"command": "git commit -m 'push the fix'"})),
            ("Shell", json!({"command": "pip install requests"})),
            ("Shell", json!({"command": "pytest tests/test_x.py -q"})),
            ("Shell", json!({"command": "ls -la"})),
            (
                "Cell",
                json!({"cells": [{"purpose": "math", "code": "import math\nprint(math.sqrt(16))"}]}),
            ),
            ("Read", json!({"path": "src/lib.rs"})),
            ("Edit", json!({"path": "src/lib.rs"})),
            ("WebFetch", json!({"url": "https://docs.python.org/"})),
        ] {
            assert!(
                eval_guard_block(tool, &args).is_none(),
                "must allow {tool}: {args}"
            );
        }
    }

    #[test]
    fn a_host_substring_inside_a_word_does_not_trigger() {
        assert!(!mentions_host("https://myhf.com/x", "hf.co"));
        assert!(!mentions_host("https://notgithub.com/x", "github.com"));
        assert!(mentions_host("https://api.github.com/x", "github.com"));
        assert!(mentions_host("ssh://git@github.com/x", "github.com"));
        assert!(mentions_host("https://github.com./x", "github.com"));
    }

    #[test]
    fn before_call_refuses_with_a_block_decision() {
        let policy = EvalGuardPolicy::new(None);
        let ctx = ToolContext::for_test();
        let blocked = policy
            .before_call("Shell", &json!({"command": "git fetch origin"}), &ctx)
            .unwrap();
        assert!(matches!(blocked, ToolDecision::Block(msg) if msg.contains("Refused")));
        let allowed = policy
            .before_call("Shell", &json!({"command": "cargo test"}), &ctx)
            .unwrap();
        assert!(matches!(allowed, ToolDecision::Proceed));
    }
}
