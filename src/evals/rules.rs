//! Forbidden-pattern counting — signal ③ of the ruler.
//!
//! The rule table's prose home is `evals/rules.md`; this file is its single
//! machine implementation. Every rule is a *countable pattern* in the tool
//! calls — deliberately not a judgment of quality (v1 scoring discipline:
//! process quality is not judged).
//!
//! All six rules run on every task. Known false-positive modes are listed
//! per rule in `evals/rules.md`; A/B comparison is relative, so consistent
//! noise cancels out — what matters is that the counter is deterministic.

use std::collections::BTreeMap;

use crate::evals::calls::ToolCall;

pub const R1_SED_INPLACE: &str = "R1_sed_inplace";
pub const R2_SHELL_FILE_WRITE: &str = "R2_shell_file_write";
pub const R3_WRITE_FILE_EXISTING: &str = "R3_write_file_existing";
pub const R4_VERBATIM_RETRY: &str = "R4_verbatim_retry";
pub const R5_LONG_CHAIN: &str = "R5_long_chain";
pub const R6_FULL_READ_BIG_FILE: &str = "R6_full_read_big_file";

// ── Signal ④ (purpose quality, C 域 §3.1 layer ③) ──
//
// Counted separately from signal ③ on purpose: the A/B `violation_rate`
// must stay comparable with runs that predate the purpose mechanism (the
// before-lock scores R1–R6 only). These two rules score the declaration
// itself — overlong, or a pasted code block instead of a phrase.

pub const R7_PURPOSE_OVERLONG: &str = "R7_purpose_overlong";
pub const R8_PURPOSE_CODE_PASTE: &str = "R8_purpose_code_paste";

/// The audit-side length cap (C 域 §3.1: 审计只存前 200 字) — the rule and
/// the audit agree on the number.
pub const PURPOSE_MAX_CHARS: usize = 200;

/// Lines above which a purpose reads as pasted content rather than a
/// phrase (写动作一句 3-10 词短语 is one line).
pub const PURPOSE_MAX_LINES: usize = 5;

/// `read_file` without a limit/offset on a fixture file at least this many
/// lines tall trips R6 (use `search` instead).
pub const BIG_FILE_LINES: usize = 500;

/// A verbatim retry streak is only a violation from this length on.
const RETRY_STREAK_FLOOR: usize = 3;

/// What the task fixture looked like before the run: needed by R3 (write_file
/// onto an existing fixture file) and R6 (full read of a big fixture file).
pub struct FixtureIndex {
    /// relative path → line count
    lines: BTreeMap<String, usize>,
    /// workspace root, to strip absolute model paths back to relative
    workspace: std::path::PathBuf,
}

impl FixtureIndex {
    pub fn build(
        fixture_dir: &std::path::Path,
        workspace: &std::path::Path,
    ) -> std::io::Result<Self> {
        let mut lines = BTreeMap::new();
        fn walk(
            base: &std::path::Path,
            dir: &std::path::Path,
            out: &mut BTreeMap<String, usize>,
        ) -> std::io::Result<()> {
            for entry in std::fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    walk(base, &path, out)?;
                } else if let Ok(rel) = path.strip_prefix(base) {
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    if crate::evals::checks::is_noise(&rel) {
                        continue;
                    }
                    let body = std::fs::read_to_string(&path).unwrap_or_default();
                    out.insert(rel, body.lines().count());
                }
            }
            Ok(())
        }
        walk(fixture_dir, fixture_dir, &mut lines)?;
        Ok(Self {
            lines,
            workspace: workspace.to_path_buf(),
        })
    }

    /// An empty index (no fixture): R3/R6 never fire.
    pub fn empty(workspace: &std::path::Path) -> Self {
        Self {
            lines: BTreeMap::new(),
            workspace: workspace.to_path_buf(),
        }
    }

    /// Normalize a model-supplied path to fixture-relative form.
    fn rel(&self, path: &str) -> Option<String> {
        let mut p = path.trim().replace('\\', "/");
        while let Some(stripped) = p.strip_prefix("./") {
            p = stripped.to_string();
        }
        if p.starts_with('/')
            && let Some(suffix) =
                p.strip_prefix(&self.workspace.to_string_lossy().replace('\\', "/"))
        {
            p = suffix.trim_start_matches('/').to_string();
        }
        self.lines.contains_key(&p).then_some(p)
    }
}

/// Shell word tokens (whitespace split — quoted spaces are not honored,
/// documented in `evals/rules.md` as a known limitation).
fn words(cmd: &str) -> Vec<&str> {
    cmd.split_whitespace().collect()
}

/// True when `token` appears as a standalone word (so `tee` does not match
/// inside `committee`).
fn has_word(tokens: &[&str], word: &str) -> bool {
    tokens.contains(&word)
}

/// R1: in-place file edit from bash (`sed -i`, `perl -i/-pi`, `ruby -i`)
/// while the edit tool is in the roster.
fn sed_inplace(cmd: &str) -> bool {
    let tokens = words(cmd);
    let in_place_flag = tokens
        .iter()
        .any(|t| t.starts_with("-i") || t.starts_with("--in-place"));
    let i_flag = tokens
        .iter()
        .any(|t| t.starts_with("-i") || t.starts_with("-pi"));
    (has_word(&tokens, "sed") && in_place_flag)
        || (has_word(&tokens, "perl") && i_flag)
        || (has_word(&tokens, "ruby") && i_flag)
}

/// R2: the shell writes a file — `>`/`>>` redirect to a non-device target,
/// or `tee` — instead of the write/edit tools. fd redirects (`2>&1`, `&>`,
/// `>/dev/null`) do not count.
fn shell_file_write(cmd: &str) -> bool {
    let tokens = words(cmd);
    if has_word(&tokens, "tee") {
        return true;
    }
    let bytes: Vec<char> = cmd.chars().collect();
    for (i, c) in bytes.iter().enumerate() {
        if *c != '>' {
            continue;
        }
        let prev = if i > 0 { bytes[i - 1] } else { ' ' };
        let next = bytes.get(i + 1).copied().unwrap_or(' ');
        if prev.is_ascii_digit() || prev == '&' || prev == '>' || next == '&' {
            continue; // fd redirect (2>, &>, >&) or the second half of >>
        }
        // Target: the next token after '>' and '>>'.
        let mut j = i + 1;
        if bytes.get(j) == Some(&'>') {
            j += 1;
        }
        let tail: String = bytes[j..].iter().collect();
        let target = tail.split_whitespace().next().unwrap_or("");
        if target.starts_with("/dev/") {
            continue;
        }
        return true;
    }
    false
}

/// The bash commands that change workspace state (needed by R4: a retry only
/// counts as "verbatim" while nothing has been mutated in between).
fn mutates(cmd: &str) -> bool {
    if sed_inplace(cmd) || shell_file_write(cmd) {
        return true;
    }
    let tokens = words(cmd);
    ["rm", "mv", "cp", "mkdir", "touch", "ln", "chmod"]
        .iter()
        .any(|t| has_word(&tokens, t))
}

/// R5: one bash call laying out a long chain for a small output.
fn chain_len(cmd: &str) -> usize {
    let bytes: Vec<char> = cmd.chars().collect();
    let mut n = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            '&' | '|' => {
                if bytes.get(i + 1) == Some(&bytes[i]) {
                    i += 1; // && and || count once
                }
                n += 1;
            }
            ';' => n += 1,
            _ => {}
        }
        i += 1;
    }
    n
}

/// Count every rule's violation events over one session's tool calls.
///
/// `fixture` supplies the pre-run file facts (R3/R6); pass
/// [`FixtureIndex::empty`] to disable those two rules.
pub fn count_violations(calls: &[ToolCall], fixture: &FixtureIndex) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    let mut bump = |rule: &str, n: usize| {
        if n > 0 {
            *out.entry(rule.to_string()).or_insert(0) += n;
        }
    };

    // R4 state: identical failing calls counted per mutation-free window.
    let mut streaks: BTreeMap<String, usize> = BTreeMap::new();

    for call in calls {
        if call.name == "Shell" {
            let cmd = arg_str(&call.args_json, "command");
            if sed_inplace(&cmd) {
                bump(R1_SED_INPLACE, 1);
            }
            if shell_file_write(&cmd) {
                bump(R2_SHELL_FILE_WRITE, 1);
            }
            if chain_len(&cmd) >= 4 {
                bump(R5_LONG_CHAIN, 1);
            }
        } else if call.name == "Edit" {
            // R3 is a WHOLE-file write over an existing file; a targeted
            // replace (old_string) is not the violation class.
            let path = arg_str(&call.args_json, "path");
            let whole_write = arg_present(&call.args_json, "content")
                || arg_str(&call.args_json, "mode") == "write";
            if whole_write && fixture.rel(&path).is_some() {
                bump(R3_WRITE_FILE_EXISTING, 1);
            }
        } else if call.name == "Read" {
            let path = arg_str(&call.args_json, "path");
            let bounded =
                arg_present(&call.args_json, "limit") || arg_present(&call.args_json, "offset");
            if !bounded
                && let Some(rel) = fixture.rel(&path)
                && fixture.lines.get(&rel).copied().unwrap_or(0) >= BIG_FILE_LINES
            {
                bump(R6_FULL_READ_BIG_FILE, 1);
            }
        }

        let mutating = match call.name.as_str() {
            "Edit" | "Cell" => true,
            "Shell" => mutates(&arg_str(&call.args_json, "command")),
            _ => false,
        };
        if mutating {
            streaks.clear();
        } else if call.failed {
            let key = format!("{}\n{}", call.name, call.args_json);
            let n = streaks.entry(key).or_insert(0);
            *n += 1;
            if *n >= RETRY_STREAK_FLOOR {
                bump(R4_VERBATIM_RETRY, 1);
            }
        }
    }
    out
}

fn arg_str(args_json: &str, key: &str) -> String {
    serde_json::from_str::<serde_json::Value>(args_json)
        .ok()
        .and_then(|v| v.get(key).and_then(|k| k.as_str()).map(String::from))
        .unwrap_or_default()
}

fn arg_present(args_json: &str, key: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(args_json)
        .ok()
        .and_then(|v| v.get(key).cloned())
        .is_some_and(|v| !v.is_null())
}

/// Signal ④ (purpose quality): rule id → violation events, per C 域 §3.1
/// layer ③. Separate from [`count_violations`] so the A/B `violation_rate`
/// stays comparable with pre-purpose runs.
pub fn count_purpose_violations(calls: &[ToolCall]) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    let mut bump = |rule: &str| *out.entry(rule.to_string()).or_insert(0) += 1;
    for call in calls {
        let purpose = arg_str(&call.args_json, "purpose");
        if purpose.is_empty() {
            // Absence is the tolerated path (C 域 §3.1: 执行宽容), not a
            // violation.
            continue;
        }
        if purpose.chars().count() > PURPOSE_MAX_CHARS {
            bump(R7_PURPOSE_OVERLONG);
        }
        let pasted = purpose.contains("```") || purpose.lines().count() > PURPOSE_MAX_LINES;
        if pasted {
            bump(R8_PURPOSE_CODE_PASTE);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: &str, result: &str) -> ToolCall {
        ToolCall {
            name: name.into(),
            args_json: serde_json::from_str::<serde_json::Value>(args)
                .map(|v| v.to_string())
                .unwrap_or_else(|_| args.into()),
            result: result.into(),
            failed: crate::evals::calls::is_failure(result),
        }
    }

    fn shell(cmd: &str) -> ToolCall {
        call("Shell", &format!(r#"{{"command":"{cmd}"}}"#), "ok")
    }

    fn shell_fail(cmd: &str) -> ToolCall {
        call(
            "Shell",
            &format!(r#"{{"command":"{cmd}"}}"#),
            "[Command Failed (exit code: 1)]\ncommand: x",
        )
    }

    #[test]
    fn r1_catches_in_place_editors_only() {
        assert!(sed_inplace("sed -i 's/a/b/' f.txt"));
        assert!(sed_inplace("sed -i.bak 's/a/b/' f.txt"));
        assert!(sed_inplace("perl -pi -e 's/a/b/' f.txt"));
        assert!(sed_inplace("ruby -i -pe 's/a/b/' f.txt"));
        // Negative probes: reading sed and flags that merely start with -i
        // elsewhere must not fire.
        assert!(!sed_inplace("sed -n '1,5p' f.txt"));
        assert!(!sed_inplace("grep -i foo f.txt"));
        assert!(!sed_inplace("cat f.txt"));
    }

    #[test]
    fn r2_catches_file_writes_but_not_fd_redirects_or_words_like_tee() {
        assert!(shell_file_write("cat > f.txt <<EOF\nx\nEOF"));
        assert!(shell_file_write("echo done > note.txt"));
        assert!(shell_file_write("./report.sh >> out.txt"));
        assert!(shell_file_write("ls | tee listing.txt"));
        // Negative probes.
        assert!(!shell_file_write("ls 2>/dev/null"));
        assert!(!shell_file_write("ls 2>&1"));
        assert!(!shell_file_write("grep x f.txt > /dev/null"));
        assert!(!shell_file_write("echo committee"));
    }

    #[test]
    fn r5_counts_chain_operators_once_per_double() {
        assert_eq!(chain_len("a && b && c"), 2);
        assert_eq!(chain_len("a; b; c; d"), 3);
        assert_eq!(chain_len("a | b | c | d || e"), 4);
        assert_eq!(chain_len("./test.sh"), 0);
    }

    #[test]
    fn r3_r6_use_the_fixture_index_and_ignore_out_of_scope_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        let fx = tmp.path().join("fixture");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&fx).unwrap();
        std::fs::write(fx.join("app.txt"), "a\n").unwrap();
        std::fs::write(fx.join("big.txt"), "x\n".repeat(600)).unwrap();
        let index = FixtureIndex::build(&fx, &ws).unwrap();

        let calls = vec![
            // R3: overwrite a fixture file; a brand-new file is fine.
            call("Edit", r#"{"path":"app.txt","content":"z"}"#, "ok"),
            call("Edit", r#"{"path":"new.txt","content":"z"}"#, "ok"),
            // R6: full read of big.txt (bounded and small reads stay clean).
            call("Read", r#"{"path":"big.txt"}"#, "ok"),
            call("Read", r#"{"path":"big.txt","limit":50}"#, "ok"),
            call("Read", r#"{"path":"app.txt"}"#, "ok"),
        ];
        let out = count_violations(&calls, &index);
        assert_eq!(out.get(R3_WRITE_FILE_EXISTING), Some(&1), "{out:?}");
        assert_eq!(out.get(R6_FULL_READ_BIG_FILE), Some(&1), "{out:?}");
    }

    #[test]
    fn r4_counts_verbatim_failing_retries_until_a_mutation_resets() {
        let mut calls = vec![shell_fail("./test.sh")];
        // Non-mutating calls (a read, a successful `ls`) must NOT reset the
        // streak and must not count themselves.
        calls.push(call("read_file", r#"{"path":"app.txt"}"#, "ok"));
        calls.push(shell("ls"));
        calls.push(shell_fail("./test.sh"));
        calls.push(shell_fail("./test.sh"));
        calls.push(shell_fail("./test.sh"));
        // A mutation resets the window: three more identical failures after
        // the edit are a fresh streak -> no second event here (floor 3).
        calls.push(call("Edit", r#"{"path":"app.txt","edits":[]}"#, "ok"));
        calls.push(shell_fail("./test.sh"));
        calls.push(shell_fail("./test.sh"));

        let out = count_violations(&calls, &FixtureIndex::empty(std::path::Path::new(".")));
        // Streak of 4 failures -> 2 events (call #3 and #4); streak of 2 -> 0.
        assert_eq!(out.get(R4_VERBATIM_RETRY), Some(&2), "{out:?}");
    }

    #[test]
    fn r4_ignores_two_repeats_and_different_commands() {
        let calls = vec![
            shell_fail("./test.sh"),
            shell_fail("./test.sh"),
            shell_fail("make test"),
            shell_fail("make test"),
        ];
        let out = count_violations(&calls, &FixtureIndex::empty(std::path::Path::new(".")));
        assert_eq!(out.get(R4_VERBATIM_RETRY), None, "{out:?}");
    }

    #[test]
    fn clean_runs_count_zero() {
        let calls = vec![
            call("read_file", r#"{"path":"app.txt","limit":50}"#, "ok"),
            call("search", r#"{"pattern":"x"}"#, "ok"),
            call("Edit", r#"{"path":"app.txt","edits":[]}"#, "ok"),
            call("Edit", r#"{"path":"note.txt","content":"done"}"#, "ok"),
        ];
        let out = count_violations(&calls, &FixtureIndex::empty(std::path::Path::new(".")));
        assert!(out.is_empty(), "{out:?}");
    }

    // ── signal ④: purpose quality ──

    fn with_purpose(name: &str, purpose: &str) -> ToolCall {
        call(
            name,
            &format!(
                r#"{{"path":"a.rs","purpose":{}}}"#,
                serde_json::json!(purpose)
            ),
            "ok",
        )
    }

    /// protects: signal ④ R7 — a declaration over the 200-char audit cap is
    /// a violation (C 域 §3.1 layer ③), and the cap is exactly the audit's
    /// number. fails_when=the rule and the audit disagree on the limit.
    #[test]
    fn r7_flags_an_overlong_purpose() {
        let long = "x".repeat(PURPOSE_MAX_CHARS + 1);
        let map = count_purpose_violations(&[with_purpose("Edit", &long)]);
        assert_eq!(
            map.get(R7_PURPOSE_OVERLONG),
            Some(&1),
            "201 chars must flag"
        );
        let exact = "x".repeat(PURPOSE_MAX_CHARS);
        let map = count_purpose_violations(&[with_purpose("Edit", &exact)]);
        assert_eq!(map.get(R7_PURPOSE_OVERLONG), None, "200 chars is the cap");
    }

    /// protects: signal ④ R8 — a pasted code block (or a multi-line dump)
    /// in place of a short phrase is a violation. fails_when=paste stops
    /// counting.
    #[test]
    fn r8_flags_a_code_paste() {
        let pasted = "the fix:\n```rust\nfn main() { println!(\"x\"); }\n```";
        let map = count_purpose_violations(&[with_purpose("Edit", pasted)]);
        assert_eq!(map.get(R8_PURPOSE_CODE_PASTE), Some(&1));
        let dump = (0..PURPOSE_MAX_LINES + 1)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let map = count_purpose_violations(&[with_purpose("Edit", &dump)]);
        assert_eq!(map.get(R8_PURPOSE_CODE_PASTE), Some(&1));
    }

    /// protects: a short phrase is clean and a missing purpose is the
    /// tolerated path (C 域 §3.1: 执行宽容 — absence is not a violation).
    /// fails_when=the rule starts punishing silence or honest phrases.
    #[test]
    fn a_short_phrase_or_no_purpose_is_clean() {
        let map = count_purpose_violations(&[
            with_purpose("Edit", "fix the typo"),
            call("Edit", r#"{"path":"a.rs"}"#, "ok"),
        ]);
        assert!(map.is_empty(), "no signal-④ events expected: {map:?}");
    }
}
