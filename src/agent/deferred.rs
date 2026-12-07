//! Which tools phimint mounts, which it only names, and which mount
//! themselves on events (tool-adjustment-design §1.3).
//!
//! The init face is fixed (2026-11-20 用户拍板; re-pinned 2026-12-05 by the
//! face redesign): the mounted set is pinned by `src/agent/tests/tool_face.rs`
//! and grows only on an explicit decision — update that count on purpose.
//! Everything in [`DEFERRED_TOOLS`] is named-only at init and loads on demand
//! via `tool_search`. Everything in [`TRIGGERED_TOOLS`] is off the wire at
//! init too, but the harness mounts it when the work event needs it (a file
//! edit, a pty session, a window rotation) — see `crate::agent::trigger`.
//! Reference point: Claude Code mounts 13; fewer is better.
//!
//! Two lists feed one table: the roster in the system prompt and the
//! candidates `tool_search` can open. Two lists written separately drift —
//! the roster promises something the opener cannot find. Build both from
//! these tables and they cannot.

/// `(name, capability)` for tools named in the roster but not mounted.
///
/// Grouped by the capability the model would actually want — it decides *what
/// it needs*, then opens that group.
pub const DEFERRED_TOOLS: &[(&str, &str)] = &[
    ("view_image", "read a picture's contents"),
    ("send_message", "delegate independent work to a sub-agent"),
    ("close_agent", "delegate independent work to a sub-agent"),
    ("list_agents", "delegate independent work to a sub-agent"),
    ("current_model", "ask which model is serving this session"),
    ("tool_register", "mount a script as a callable tool"),
    ("memory_write", "remember across sessions"),
    ("memory_list", "remember across sessions"),
    ("memory_delete", "remember across sessions"),
    ("notes_write", "keep working notes"),
    ("task_cancel", "stop a background task"),
    ("web_fetch", "fetch a web page as text"),
];

/// `(name, trigger)` for tools the harness mounts on events (design §3.1).
/// Off the wire at init like [`DEFERRED_TOOLS`], but they arrive on their own
/// — `tool_search` remains the early-opener escape hatch (e.g. a shell
/// script that edits files never fires the write-path trigger).
pub const TRIGGERED_TOOLS: &[(&str, &str)] = &[
    ("verify", "after a file edit (write path)"),
    ("diagnostics", "after a file edit (write path)"),
    ("history", "at a window rotation"),
    ("notes_read", "at a window rotation"),
    (
        "write_handoff",
        "at a window rotation (when the closing reminder fires)",
    ),
    ("task_output", "when a pty session starts"),
    ("task_input", "when a pty session starts"),
];

/// The roster block appended to the system prompt — names only, no schemas.
///
/// This is Claude Code's split exactly: the prompt says *what exists*, the tool
/// description says *how to open it*. Keeping the two apart is what lets the
/// prompt stay short.
pub fn roster() -> String {
    use std::collections::BTreeMap;

    let mut by_capability: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (name, capability) in DEFERRED_TOOLS {
        by_capability.entry(capability).or_default().push(name);
    }

    let mut out = String::from(
        "\nSome tools are available but their schemas are not loaded. They are named \
         below; calling one before loading it fails. Use `tool_search` with the \
         tool's name to load it — it arrives on your next turn and stays until the \
         next window rotation (a tool with an open handle keeps its slot until the \
         handle closes; an idle tool drops back to this list after a while). Reopening \
         is cheap.\n\n",
    );
    for (capability, names) in by_capability {
        out.push_str(&format!("- {capability}: `{}`\n", names.join("`, `")));
    }

    out.push_str(
        "\nSome tools mount themselves when the work needs them and you never have to \
         open them: `verify` and `diagnostics` after a file edit, `task_output` and \
         `task_input` when a pty session starts, `history`, `notes_read` and \
         `write_handoff` at a window rotation. They arrive on their own — `tool_search` \
         can still open one early if you need it sooner.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Value: protects=one table feeding two readers — the roster the model
    /// reads and the names `tool_search` accepts must be the same list, or
    /// the model opens a tool that is not there. fails_when=a name is in the
    /// table but missing from the rendered roster. why_new=the table is new.
    /// seam=table -> prompt; no_claim=that these are the right tools to defer.
    #[test]
    fn the_roster_names_every_deferred_tool() {
        let text = roster();
        for (name, _) in DEFERRED_TOOLS {
            assert!(
                text.contains(&format!("`{name}`")),
                "the roster must name `{name}` or the model cannot open it"
            );
        }
    }

    /// Value: protects=the model's ability to act on the roster — names with
    /// no way in are names it will route around. fails_when=the roster stops
    /// naming the opener or what opening does. why_new=the roster is new.
    #[test]
    fn the_roster_says_how_to_open_and_where_it_ends() {
        let text = roster();
        assert!(text.contains("tool_search"), "name the opener: {text}");
        assert!(
            text.contains("stays until the next window rotation"),
            "say what opening costs and when it ends (the exit side is live), or the \
             model treats a drop as a bug: {text}"
        );
        assert!(
            text.contains("Reopening is cheap"),
            "and that a drop is not a loss: {text}"
        );
        assert!(
            text.contains("calling one before loading it fails"),
            "say what happens if it does not load first, or the failure reads as a bug"
        );
    }

    /// Value: protects=the trigger bucket's silent arrival — the roster must
    /// tell the model these six mount themselves, or it wastes turns searching
    /// or (worse) assumes the capability is gone. fails_when=the trigger
    /// sentence disappears or a triggered name leaks into the named-only list
    /// (two stories for one tool). why_new=the trigger bucket is new
    /// (design §3.1, P1).
    #[test]
    fn the_roster_explains_the_trigger_bucket() {
        let text = roster();
        for (name, _) in TRIGGERED_TOOLS {
            assert!(
                text.contains(&format!("`{name}`")),
                "the trigger sentence must name `{name}`"
            );
            assert!(
                !DEFERRED_TOOLS.iter().any(|(n, _)| n == name),
                "`{name}` mounts on events — it must not also read as named-only"
            );
        }
        assert!(
            text.contains("They arrive on their own"),
            "say the trigger bucket is automatic: {text}"
        );
    }
}
