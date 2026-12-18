//! Which tools phimint mounts, which it only names, and which mount
//! themselves on events (tool-adjustment-design §1.3).
//!
//! The face itself is declarative now — `crate::agent::faces` (the
//! `--profile` JSON: resident / deferred / triggered buckets plus the
//! trigger rows). This module keeps the **rendering**: the roster block in
//! the system prompt and the trigger sentence, both generated from the
//! profile. The mounted set stays pinned by `src/agent/tests/tool_face.rs`
//! and grows only on an explicit decision — update the pin on purpose.
//! Everything the profile puts in `deferred` is named-only at init and
//! loads on demand via `tool_search`. Everything in `triggered` is off the
//! wire at init too, but the harness mounts it when the work event needs
//! it (a file edit, a pty session, a window rotation) — see
//! `crate::agent::trigger`.
//!
//! Two lists feed one table: the roster in the system prompt and the
//! candidates `tool_search` can open. Two lists written separately drift —
//! the roster promises something the opener cannot find. Build both from
//! the profile and they cannot.

use super::faces::{EventKind, FaceProfile, TriggerRow};

/// The roster block appended to the system prompt — names only, no schemas.
///
/// This is Claude Code's split exactly: the prompt says *what exists*, the tool
/// description says *how to open it*. Keeping the two apart is what lets the
/// prompt stay short.
///
/// Two honesty rules shape the render: the named-only block needs its opener
/// (`tool_search`) to be mountable, and the trigger sentence drops its "open
/// one early" tail when the opener is gone. The shipped face renders
/// byte-identical to the pre-profile text (`face_default_roster_is_byte_
/// identical` pins the bytes — the wire-budget pin counts them).
pub fn roster(profile: &FaceProfile) -> String {
    use std::collections::BTreeMap;

    let mut out = String::new();

    if profile.opener_on() && !profile.deferred().is_empty() {
        let mut by_capability: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for entry in profile.deferred() {
            by_capability
                .entry(&entry.capability)
                .or_default()
                .push(&entry.name);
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

    let clauses = trigger_clauses(profile);
    if !clauses.is_empty() {
        let suggest = if profile.opener_on() {
            " — `tool_search` can still open one early if you need it sooner".to_string()
        } else {
            String::new()
        };
        out.push_str(&format!(
            "\nSome tools mount themselves when the work needs them and you never have to \
             open them: {clauses}. They arrive on their own{suggest}.\n"
        ));
    }
    out
}

/// The event phrase for one trigger row — product copy lives here, not in
/// the profile (the JSON stays data; the wording is code). `None` = the
/// row never teaches: the `lsp_publish` push carries its own explanation
/// line, so the trigger sentence stays silent about it (this exclusion is
/// what keeps face-default's sentence byte-identical to the shipped one).
fn row_phrase(row: &TriggerRow) -> Option<String> {
    match row {
        TriggerRow::Event {
            on: EventKind::LspPublish,
            ..
        } => None,
        TriggerRow::Event {
            on: EventKind::WindowRotation,
            ..
        } => Some("at a window rotation".to_string()),
        TriggerRow::Tool { when, .. } if when.iter().any(|(k, v)| k == "pty" && *v) => {
            Some("when a pty session starts".to_string())
        }
        TriggerRow::Tool { tool, when, .. }
            if when.is_empty()
                && matches!(tool.as_str(), "edit_file" | "write_file" | "code_cell") =>
        {
            Some("after a file edit".to_string())
        }
        TriggerRow::Tool { tool, when, .. } if when.is_empty() => {
            Some(format!("after a successful `{tool}` call"))
        }
        TriggerRow::Tool { tool, when, .. } => {
            let cond: Vec<String> = when.iter().map(|(k, v)| format!("`{k}: {v}`")).collect();
            Some(format!("after `{tool}` runs with {}", cond.join(", ")))
        }
    }
}

/// The rendered trigger clause list — "" when the face wires no
/// roster-visible row. Clause style: "`a`, `b` and `c` at a window
/// rotation", clauses joined with ", ". One clause per event phrase, in
/// first-appearance order across the roster-visible rows (tool rows +
/// `window_rotation`); the names are that group's mounts in first-
/// appearance order, deduped — several write-path rows sharing the verify
/// bucket teach one clause, not three.
fn trigger_clauses(profile: &FaceProfile) -> String {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for row in profile.triggers() {
        let Some(phrase) = row_phrase(row) else {
            continue;
        };
        let slot = match groups.iter_mut().find(|(p, _)| *p == phrase) {
            Some(slot) => slot,
            None => {
                groups.push((phrase.clone(), Vec::new()));
                groups.last_mut().expect("just pushed")
            }
        };
        for name in row.mounts() {
            if !slot.1.iter().any(|n| n == name) {
                slot.1.push(name.clone());
            }
        }
    }
    groups
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(phrase, names)| {
            let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
            let joined = match quoted.len() {
                1 => quoted[0].clone(),
                _ => format!(
                    "{} and {}",
                    quoted[..quoted.len() - 1].join(", "),
                    quoted[quoted.len() - 1]
                ),
            };
            format!("{joined} {phrase}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::faces::FaceProfile;

    /// A validated custom face — the config side ("加工具 = 改配置").
    fn custom_face(v: serde_json::Value) -> FaceProfile {
        FaceProfile::from_value("t", &v).unwrap()
    }

    /// Value: protects=the default face's prompt bytes — the profile render
    /// must reproduce the shipped roster byte-identical (the wire-budget pin
    /// counts these chars; face-default 逐字等价 depends on this).
    /// fails_when=the render changes one byte. why_new=the render now comes
    /// from the profile. seam=roster; no_claim=that this wording is right.
    #[test]
    fn face_default_roster_is_byte_identical() {
        // The shipped rendering, as literals: capability groups in
        // `BTreeMap` key order, names within a group in table order.
        let golden = String::from(
            "\nSome tools are available but their schemas are not loaded. They are named below; calling one before loading it fails. Use `tool_search` with the tool's name to load it — it arrives on your next turn and stays until the next window rotation (a tool with an open handle keeps its slot until the handle closes; an idle tool drops back to this list after a while). Reopening is cheap.\n\n",
        ) + "- ask which model is serving this session: `current_model`\n"
            + "- delegate independent work to a sub-agent: `send_message`, `close_agent`, `list_agents`, `spawn_agent`\n"
            + "- fetch a web page as text: `web_fetch`\n"
            + "- keep working notes: `notes_write`\n"
            + "- load and run a skill from the catalog: `skill`\n"
            + "- map the repository's structure and symbols: `repo_map`\n"
            + "- mount a script as a callable tool: `tool_register`\n"
            + "- read a picture's contents: `view_image`\n"
            + "- remember across sessions: `memory_write`, `memory_list`, `memory_delete`\n"
            + "- stop a background task: `task_cancel`\n"
            + "- track plan steps and progress: `update_plan`\n"
            + "\nSome tools mount themselves when the work needs them and you never have to open them: `verify` and `diagnostics` after a file edit, `task_output` and `task_input` when a pty session starts, `history`, `notes_read` and `write_handoff` at a window rotation. They arrive on their own — `tool_search` can still open one early if you need it sooner.\n";
        assert_eq!(roster(&FaceProfile::face_default()), golden);
    }

    /// Value: protects=one face feeding two readers — the roster the model
    /// reads and the names `tool_search` accepts must come from the same
    /// declaration. fails_when=a name sits in the profile's deferred bucket
    /// but misses the rendered roster. why_new=the profile is the source.
    #[test]
    fn the_roster_names_every_deferred_tool() {
        let face = FaceProfile::face_default();
        let text = roster(&face);
        for entry in face.deferred() {
            assert!(
                text.contains(&format!("`{}`", entry.name)),
                "the roster must name `{}` or the model cannot open it",
                entry.name
            );
        }
    }

    /// Value: protects=the model's ability to act on the roster — names with
    /// no way in are names it will route around. fails_when=the roster stops
    /// naming the opener or what opening does. why_new=the roster is new.
    #[test]
    fn the_roster_says_how_to_open_and_where_it_ends() {
        let text = roster(&FaceProfile::face_default());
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
        let face = FaceProfile::face_default();
        let text = roster(&face);
        for name in face.triggered() {
            assert!(
                text.contains(&format!("`{name}`")),
                "the trigger sentence must name `{name}`"
            );
            assert!(
                !face.deferred().iter().any(|e| e.name == name),
                "`{name}` mounts on events — it must not also read as named-only"
            );
        }
        assert!(
            text.contains("They arrive on their own"),
            "say the trigger bucket is automatic: {text}"
        );
    }

    /// Value: protects=行推导的覆盖面 — every name a roster-visible row
    /// mounts is taught in the sentence (the old clause-table coverage pin,
    /// now derived from the rows). fails_when=a mounted name is never named.
    /// why_new=the sentence renders from profile rows now.
    #[test]
    fn every_roster_visible_mount_is_taught() {
        for face in [FaceProfile::face_default(), FaceProfile::face_lite()] {
            let text = roster(&face);
            for row in face.triggers() {
                let visible = !matches!(
                    row,
                    TriggerRow::Event {
                        on: EventKind::LspPublish,
                        ..
                    }
                );
                if !visible {
                    continue;
                }
                for name in row.mounts() {
                    assert!(
                        text.contains(&format!("`{name}`")),
                        "{}: `{name}` mounts on a visible row but the sentence never names it",
                        face.name()
                    );
                }
            }
        }
    }

    /// Value: protects=触发句只渲染 roster 可见行 — an `lsp_publish` row
    /// never teaches (the push carries its own line) and rows sharing an
    /// event phrase merge into one clause (three write-path rows teach one
    /// "after a file edit", not three). fails_when=lsp_publish leaks into
    /// the sentence or same-phrase rows duplicate. why_new=the row-driven
    /// render is new (2026-12-10 拍板). seam=roster.
    #[test]
    fn the_trigger_sentence_renders_roster_visible_rows_only() {
        // face-default carries the lsp_publish row; the sentence is still
        // exactly three clauses.
        let text = roster(&FaceProfile::face_default());
        assert!(
            !text.contains("lsp_publish"),
            "the push teaches itself; the sentence stays silent: {text}"
        );
        assert_eq!(
            text.matches("after a file edit").count(),
            1,
            "same-phrase rows merge into one clause: {text}"
        );

        // face-lite has no opener — the sentence drops its tail but keeps
        // the clauses.
        let text = roster(&FaceProfile::face_lite());
        assert!(
            text.contains(
                "`verify` after a file edit, `task_output` and `task_input` \
             when a pty session starts, `history`, `notes_read` and `write_handoff` at a \
             window rotation"
            ),
            "{text}"
        );
        assert!(!text.contains("open one early"), "{text}");
    }

    /// Value: protects=开集触发句的通用短语 — a row the phrase vocabulary
    /// does not know still teaches its mounts, in honest words ("after a
    /// successful `X` call"), instead of vanishing silently. fails_when=a
    /// new tool row loses its clause. why_new=the vocabulary is a fallback,
    /// not a gate (the old const table silently dropped strangers).
    #[test]
    fn an_unfamiliar_row_gets_an_honest_generic_phrase() {
        let face = custom_face(serde_json::json!({
            "name": "t",
            "tools": {"resident": ["web_fetch"], "deferred": [],
                      "triggered": ["verify"]},
            "triggers": [{"tool": "web_fetch", "mount": ["verify"]}]
        }));
        let text = roster(&face);
        assert!(
            text.contains("`verify` after a successful `web_fetch` call"),
            "{text}"
        );
    }

    /// Value: protects=roster honesty on a face without the opener — the
    /// named-only block goes whole (its names are unopenable) and the
    /// trigger sentence drops its "open one early" tail. fails_when=a dead
    /// opener is taught or unopenable names survive. why_new=the profile
    /// render is new (the old deny-drop test's face-side successor).
    #[test]
    fn the_roster_drops_the_named_only_block_without_the_opener() {
        // Opener gone, deferred gone too (face-lite shape): no named-only
        // block at all.
        let text = roster(&FaceProfile::face_lite());
        assert!(
            !text.contains("tool_search"),
            "no dead opener taught: {text}"
        );
        assert!(!text.contains("web_fetch"), "{text}");
        assert!(text.contains("They arrive on their own"), "{text}");
        assert!(!text.contains("open one early"), "{text}");

        // Opener gone but deferred declared: names unopenable — the
        // named-only block goes whole (naming them is a trap). The trigger
        // sentence may still name a row's trigger *source* (`web_fetch`
        // here) — that is the event, not a taught tool.
        let face = custom_face(serde_json::json!({
            "name": "t",
            "tools": {"resident": [], "deferred": [
                {"name": "web_fetch", "capability": "fetch a web page as text"}],
                "triggered": ["verify"]},
            "triggers": [{"tool": "web_fetch", "mount": ["verify"]}]
        }));
        let text = roster(&face);
        assert!(
            !text.contains("fetch a web page as text"),
            "an unopenable name is named nowhere: {text}"
        );
    }
}
