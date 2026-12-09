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

/// The init face by **name** — the other half of the decision record whose
/// count lives in `src/agent/tests/tool_face.rs` (`INIT_MOUNTED_TOOLS`): the
/// pin asserts the wire carries exactly these names, and the deny list
/// validates against this table. Count and names move together, on purpose.
/// (The tool names are wire strings — see `tools/mod.rs` for the naming law.)
pub const RESIDENT_TOOLS: &[&str] = &[
    "tool_search",
    "ask_user",
    "skill",
    "update_plan",
    "read_file",
    "write_file",
    "edit_file",
    "list_files",
    "search",
    "execute_command",
    "code_cell",
    "spawn_agent",
    "repo_map",
];

/// Every name the face knows — the universe an `agent.tool_face.deny` entry
/// may name: the three buckets, nothing else.
pub fn known_tool_names() -> impl Iterator<Item = &'static str> {
    RESIDENT_TOOLS
        .iter()
        .chain(DEFERRED_TOOLS.iter().map(|(name, _)| name))
        .chain(TRIGGERED_TOOLS.iter().map(|(name, _)| name))
        .copied()
}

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
///
/// `deny` filters both readers from the same tables (the roster here and
/// `tool_search`'s candidates in `build.rs`), so a denied name is named
/// nowhere. Two honesty rules on top of the filter: the named-only block
/// needs its opener (`tool_search`) to be mountable, and the trigger sentence
/// drops its "open one early" tail when the opener is gone. An empty deny
/// renders byte-identical to the shipped face.
pub fn roster(deny: &super::face_deny::FaceDeny) -> String {
    use std::collections::BTreeMap;

    let mut out = String::new();

    let deferred: Vec<(&str, &str)> = DEFERRED_TOOLS
        .iter()
        .copied()
        .filter(|(name, _)| !deny.denies(name))
        .collect();
    if !deny.denies("tool_search") && !deferred.is_empty() {
        let mut by_capability: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (name, capability) in deferred {
            by_capability.entry(capability).or_default().push(name);
        }

        out.push_str(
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
    }

    let clauses = trigger_clauses(deny);
    if !clauses.is_empty() {
        let suggest = if deny.denies("tool_search") {
            String::new()
        } else {
            " — `tool_search` can still open one early if you need it sooner".to_string()
        };
        out.push_str(&format!(
            "\nSome tools mount themselves when the work needs them and you never have to \
             open them: {clauses}. They arrive on their own{suggest}.\n"
        ));
    }
    out
}

/// The trigger sentence's clauses — `(event, names)` in sentence order. The
/// names are the bucket's members split by the event that mounts them;
/// `the_trigger_clauses_cover_the_bucket` pins the two together.
const TRIGGER_CLAUSES: &[(&str, &[&str])] = &[
    ("after a file edit", &["verify", "diagnostics"]),
    ("when a pty session starts", &["task_output", "task_input"]),
    (
        "at a window rotation",
        &["history", "notes_read", "write_handoff"],
    ),
];

/// The rendered trigger clause list — "" when the deny list emptied the
/// bucket. Clause style: "`a`, `b` and `c` at a window rotation", clauses
/// joined with ", ".
fn trigger_clauses(deny: &super::face_deny::FaceDeny) -> String {
    TRIGGER_CLAUSES
        .iter()
        .filter_map(|(event, names)| {
            let kept: Vec<&str> = names.iter().copied().filter(|n| !deny.denies(n)).collect();
            if kept.is_empty() {
                return None;
            }
            let quoted: Vec<String> = kept.iter().map(|n| format!("`{n}`")).collect();
            let joined = match quoted.len() {
                1 => quoted[0].clone(),
                _ => format!(
                    "{} and {}",
                    quoted[..quoted.len() - 1].join(", "),
                    quoted[quoted.len() - 1]
                ),
            };
            Some(format!("{joined} {event}"))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Value: protects=the default face's prompt bytes — the deny filter
    /// must render the shipped roster byte-identical when nothing is denied
    /// (the wire-budget pin counts these chars). fails_when=an empty deny
    /// changes one byte. why_new=the deny filter is new. seam=roster;
    /// no_claim=that this roster wording is the right wording.
    #[test]
    fn an_empty_denies_roster_is_byte_identical() {
        // The shipped (pre-deny) rendering, as literals: capability groups in
        // `BTreeMap` key order, names within a group in table order.
        let golden = String::from(
            "\nSome tools are available but their schemas are not loaded. They are named below; calling one before loading it fails. Use `tool_search` with the tool's name to load it — it arrives on your next turn and stays until the next window rotation (a tool with an open handle keeps its slot until the handle closes; an idle tool drops back to this list after a while). Reopening is cheap.\n\n",
        ) + "- ask which model is serving this session: `current_model`\n"
            + "- delegate independent work to a sub-agent: `send_message`, `close_agent`, `list_agents`\n"
            + "- fetch a web page as text: `web_fetch`\n"
            + "- keep working notes: `notes_write`\n"
            + "- mount a script as a callable tool: `tool_register`\n"
            + "- read a picture's contents: `view_image`\n"
            + "- remember across sessions: `memory_write`, `memory_list`, `memory_delete`\n"
            + "- stop a background task: `task_cancel`\n"
            + "\nSome tools mount themselves when the work needs them and you never have to open them: `verify` and `diagnostics` after a file edit, `task_output` and `task_input` when a pty session starts, `history`, `notes_read` and `write_handoff` at a window rotation. They arrive on their own — `tool_search` can still open one early if you need it sooner.\n";
        assert_eq!(
            roster(&super::super::face_deny::FaceDeny::default()),
            golden
        );
    }

    /// Value: protects=one table feeding two readers — the roster the model
    /// reads and the names `tool_search` accepts must be the same list, or
    /// the model opens a tool that is not there. fails_when=a name is in the
    /// table but missing from the rendered roster. why_new=the table is new.
    /// seam=table -> prompt; no_claim=that these are the right tools to defer.
    #[test]
    fn the_roster_names_every_deferred_tool() {
        let text = roster(&super::super::face_deny::FaceDeny::default());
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
        let text = roster(&super::super::face_deny::FaceDeny::default());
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
    /// tell the model these mount themselves, or it wastes turns searching
    /// or (worse) assumes the capability is gone. fails_when=the trigger
    /// sentence disappears or a triggered name leaks into the named-only list
    /// (two stories for one tool). why_new=the trigger bucket is new
    /// (design §3.1, P1).
    #[test]
    fn the_roster_explains_the_trigger_bucket() {
        let text = roster(&super::super::face_deny::FaceDeny::default());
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

    /// Value: protects=the clause groups against the bucket table — the
    /// sentence is rendered from `TRIGGER_CLAUSES`, so a name added to the
    /// bucket without a clause (or a clause naming a stranger) leaves the
    /// model untaught. fails_when=the two name sets differ. why_new=the
    /// sentence is now rendered, not literal.
    #[test]
    fn the_trigger_clauses_cover_the_bucket() {
        let mut from_clauses: Vec<&str> = TRIGGER_CLAUSES
            .iter()
            .flat_map(|(_, names)| names.iter().copied())
            .collect();
        let mut from_bucket: Vec<&str> = TRIGGERED_TOOLS.iter().map(|(n, _)| *n).collect();
        from_clauses.sort_unstable();
        from_bucket.sort_unstable();
        assert_eq!(
            from_clauses, from_bucket,
            "every trigger-bucket tool needs a clause and no clause names a stranger"
        );
    }

    /// Value: protects=deny honesty in the roster — a denied name must be
    /// named nowhere, and a dead opener must not be taught as the way in.
    /// fails_when=a denied name survives in the text, or the opener is taught
    /// while denied (the model would aim at a tool that is not there).
    /// why_new=the deny filter is new.
    #[test]
    fn the_roster_drops_denied_names_and_the_dead_opener() {
        // Opener alive: survivors stay, denied names are gone everywhere.
        let deny = super::super::face_deny::FaceDeny::new(&[
            "web_fetch".to_string(),
            "task_cancel".to_string(),
        ])
        .unwrap();
        let text = roster(&deny);
        assert!(
            !text.contains("web_fetch") && !text.contains("task_cancel"),
            "{text}"
        );
        assert!(text.contains("`view_image`"), "survivors stay: {text}");
        assert!(text.contains("tool_search"), "the opener is taught: {text}");

        // Opener denied: the named-only block goes whole — survivors there
        // are unopenable, and naming them is a trap. The trigger sentence
        // stays minus its "open one early" tail.
        let deny = super::super::face_deny::FaceDeny::new(&[
            "tool_search".to_string(),
            "web_fetch".to_string(),
        ])
        .unwrap();
        let text = roster(&deny);
        assert!(
            !text.contains("tool_search"),
            "no dead opener taught: {text}"
        );
        assert!(
            !text.contains("view_image"),
            "an unopenable name is named nowhere: {text}"
        );
        assert!(text.contains("They arrive on their own"), "{text}");
        assert!(!text.contains("open one early"), "{text}");
    }

    /// Value: protects=the universe a deny list may name — the three buckets
    /// and the resident face, no name twice (a duplicate would make the
    /// deny validation accept one meaning and purge another).
    /// fails_when=a name appears in two tables or the count drifts.
    /// why_new=known_tool_names is new.
    #[test]
    fn the_known_names_are_the_three_buckets_without_duplicates() {
        let names: Vec<&str> = known_tool_names().collect();
        assert_eq!(
            names.len(),
            RESIDENT_TOOLS.len() + DEFERRED_TOOLS.len() + TRIGGERED_TOOLS.len()
        );
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "a name sits in two buckets");
    }
}
