//! App-side skills wiring.
//!
//! The skills capability (filesystem discovery, catalog injection + prompt
//! surgery, `skill` tool, per-turn refresh middleware, telemetry) lives in
//! agent-works' `skill` module and arrives through phi-agent's re-exports.
//! This module keeps only phimint's own policy: which directories phimint
//! scans by default, and the bundled `design-canvas` routing skill (1C task 9)
//! that is materialized next to them at startup. ops-agent/db-agent just
//! supply their own directory lists.

use std::path::PathBuf;

pub use phi_agent::{
    ActiveSkillSet, SkillCatalogRefreshMiddleware, SkillResolver, SkillScope, SkillTelemetry,
    SkillTool, demote_h2_headings, refresh_catalog, render_catalog,
};

use std::io;
use std::path::Path;

/// A session-scope skill activated in this session (skill-lifetime v3).
///
/// Stores the **body**, not just the name: re-triggering with new `$ARGUMENTS`
/// refreshes the entry, and resume re-baking works even if the SKILL.md was
/// deleted mid-session (spec edge case).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct ActiveSkillEntry {
    pub name: String,
    pub body: String,
}

/// Header of the session-scope section appended to the system prompt.
///
/// Lives OUTSIDE the catalog region (`SkillCatalogRefreshMiddleware` anchors
/// on `## Skills` and bounds regions at `\n\n## `), so catalog refreshes and
/// active-skill rewrites never touch each other's bytes.
const ACTIVE_SKILLS_HEADER: &str = "## Active Skills";

/// Append the Active Skills section to a composed system prompt.
///
/// Rebuilt from `active` on every call — idempotent by construction. Bodies
/// get `demote_h2_headings` so a `## Skills` heading inside a skill body can
/// never forge a catalog anchor. Empty list → input unchanged
/// (byte-identical, same contract as the catalog's no-skills baseline).
pub(crate) fn append_active_skills(prompt: &str, active: &[ActiveSkillEntry]) -> String {
    if active.is_empty() {
        return prompt.to_string();
    }
    let mut out = String::with_capacity(prompt.len() + 256);
    out.push_str(prompt);
    out.push_str("\n\n");
    out.push_str(ACTIVE_SKILLS_HEADER);
    out.push_str(
        "\n\nThe skills below were activated by the user and remain in effect for this \
         entire session. Follow them in every turn.\n",
    );
    for entry in active {
        out.push_str(&format!(
            "\n### skill: {}\n\n{}\n",
            entry.name,
            demote_h2_headings(&entry.body)
        ));
    }
    out
}

/// Path of the per-session active-skills list (resume support).
pub(crate) fn active_skills_path(session_dir: &Path) -> PathBuf {
    session_dir.join("active_skills.json")
}

/// Mirror the session's active-skill list into the shared [`ActiveSkillSet`]
/// that the `skill` tool and catalog consult (single-injection guard, survey
/// P4). `replace` semantics: a session switch reloads from the new session's
/// list and must drop the previous session's names.
pub(crate) fn sync_active_set(set: &ActiveSkillSet, active: &[ActiveSkillEntry]) {
    set.replace(active.iter().map(|e| e.name.clone()));
}

/// Load the active-skills list; missing/corrupt file → empty (fresh state).
pub(crate) fn load_active_skills(session_dir: &Path) -> Vec<ActiveSkillEntry> {
    let path = active_skills_path(session_dir);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    match serde_json::from_str(&text) {
        Ok(list) => list,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "corrupt active_skills.json, ignoring");
            Vec::new()
        }
    }
}

/// Persist the active-skills list (sync I/O, matching `save_turn_log`).
///
/// Atomic via tmp+rename (same pattern as `persist_window_messages`): a
/// crash mid-write must never leave a corrupt file — that would silently
/// drop the session's active skills on resume.
pub(crate) fn save_active_skills(
    session_dir: &Path,
    active: &[ActiveSkillEntry],
) -> io::Result<()> {
    let path = active_skills_path(session_dir);
    let json = serde_json::to_string_pretty(active)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)
}

/// The bundled design-canvas skill (1C task 9): canvas routing judgment, when
/// to push a screen, and what goes on it. Compiled into the binary and
/// materialized into [`builtin_skills_dir`] at startup — install scripts know
/// nothing about skills.
pub const DESIGN_CANVAS_SKILL: &str = include_str!("../assets/design-canvas/SKILL.md");

/// On-demand detail for [`DESIGN_CANVAS_SKILL`]: the kind tables, theme
/// tokens, variant mechanics, and `body_html` component classes. Kept out of
/// the skill body on purpose — the skill stays a lean judgment core and the
/// vocabulary loads only when a screen is being composed.
pub const DESIGN_CANVAS_NODES: &str = include_str!("../assets/design-canvas/nodes.md");

/// Skill directories phimint scans by default (policy: the family `.claude/` convention).
///
/// Order is scan priority (later wins on name collision): the bundled
/// `~/.phimint/skills` copy is the floor, then user-level, then project-level.
/// Future configuration (`.claude/phimint.toml` `[skills] dirs`) swaps in here;
/// callers unchanged.
pub fn default_skill_dirs() -> Vec<PathBuf> {
    let home = crate::paths::home_dir();

    vec![
        builtin_skills_dir(),                // bundled (lowest priority)
        home.join(".claude").join("skills"), // user level
        PathBuf::from(".claude/skills"),     // project level (highest)
    ]
}

/// Where phimint's bundled skills live on disk — the lowest-priority scan
/// dir. Overridable by the same skill name in `~/.claude/skills` or the
/// project's `.claude/skills`.
pub fn builtin_skills_dir() -> PathBuf {
    crate::paths::home_dir().join(".phimint").join("skills")
}

/// Materialize the bundled skills under `root` (normally
/// [`builtin_skills_dir`]).
///
/// The design domain was withdrawn (tool-adjustment-design §2.6, B-4,
/// 2026-12-05): the `canvas_*` tools no longer register, so the routing
/// skill that teaches the model to push a screen has nothing to push to.
/// Materializing it would leave the model following instructions for a
/// tool that is not in its face — so the bundled design-canvas skill is
/// NOT written, and any copy an earlier build left on disk is removed.
///
/// Returns the paths written (empty while the design domain is withdrawn).
pub fn materialize_builtin_skills(root: &Path) -> io::Result<Vec<PathBuf>> {
    // The withdrawn design domain: remove the stale copy instead of
    // refreshing it. A half-removed directory would still scan as a skill.
    let skill_dir = root.join("design-canvas");
    if skill_dir.exists() {
        std::fs::remove_dir_all(&skill_dir)?;
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_dirs_layer_builtin_lowest_project_highest() {
        let dirs = default_skill_dirs();
        assert_eq!(dirs.len(), 3);
        assert_eq!(
            dirs[0],
            builtin_skills_dir(),
            "bundled skills scan first (lowest priority)"
        );
        assert!(
            dirs[1].ends_with(".claude/skills"),
            "user level second: {:?}",
            dirs[1]
        );
        assert_eq!(
            dirs[2],
            PathBuf::from(".claude/skills"),
            "project level last (highest priority)"
        );
    }

    #[test]
    fn builtin_skills_dir_sits_beside_sessions() {
        assert!(builtin_skills_dir().ends_with(".phimint/skills"));
    }

    #[test]
    fn sync_active_set_feeds_the_single_injection_guards() {
        // Survey P4 wiring (single-injection): the mirrored set is the one
        // fact the `skill` tool and the catalog consult — marking a name must
        // mark its catalog entry, and a session switch must release both.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("skills").join("deploy");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: deploy\ndescription: d\nuser-invocable: true\n---\n\nsecret body",
        )
        .unwrap();
        let resolver = SkillResolver::from_dirs(&[tmp.path().join("skills")]);

        let active = vec![ActiveSkillEntry {
            name: "deploy".to_string(),
            body: "secret body".to_string(),
        }];
        sync_active_set(resolver.active(), &active);
        let catalog = render_catalog(&resolver).unwrap();
        assert!(catalog.contains("- deploy [active]: "), "{catalog}");

        // Session switch: the list reloads empty → markers and the tool
        // guard must both release. (Match the entry line, not the bare
        // `[active]` — the usage-rules hint says the word.)
        sync_active_set(resolver.active(), &[]);
        let catalog = render_catalog(&resolver).unwrap();
        assert!(!catalog.contains("- deploy [active]"), "{catalog}");
        assert!(catalog.contains("- deploy: "), "{catalog}");
        assert!(!resolver.active().is_active("deploy"));
    }

    mod materialize {
        use super::*;

        /// The design domain was withdrawn: the routing skill is not written
        /// any more, because the `canvas_*` tools it teaches are not in the
        /// tool face. Materializing it would cost the model instructions for
        /// a tool it cannot call.
        #[test]
        fn withdrawn_design_canvas_skill_is_not_materialized() {
            let tmp = tempfile::tempdir().unwrap();
            let written = materialize_builtin_skills(tmp.path()).unwrap();
            assert!(
                written.is_empty(),
                "the withdrawn design skill must not be written: {written:?}"
            );
            assert!(
                !tmp.path().join("design-canvas").exists(),
                "the withdrawn design skill must not leave a directory behind"
            );
        }

        #[test]
        fn second_call_is_a_noop() {
            let tmp = tempfile::tempdir().unwrap();
            materialize_builtin_skills(tmp.path()).unwrap();
            assert!(
                materialize_builtin_skills(tmp.path()).unwrap().is_empty(),
                "unchanged bundled content must not be rewritten"
            );
        }

        /// A copy an earlier build left on disk is removed on the next
        /// startup — the model must not keep a routing skill for a tool
        /// that no longer registers.
        #[test]
        fn stale_copy_is_removed() {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("design-canvas");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("SKILL.md"), "stale user edit").unwrap();
            std::fs::write(dir.join("nodes.md"), "stale vocabulary").unwrap();
            let written = materialize_builtin_skills(tmp.path()).unwrap();
            assert!(written.is_empty());
            assert!(
                !dir.exists(),
                "the withdrawn design skill must be cleaned up, not refreshed"
            );
        }

        /// The withdrawn skill must not scan as a skill: the loader would
        /// otherwise put it back in the model's catalog.
        #[test]
        fn withdrawn_skill_does_not_scan_as_a_skill() {
            let tmp = tempfile::tempdir().unwrap();
            materialize_builtin_skills(tmp.path()).unwrap();
            let resolver = SkillResolver::from_dirs(&[tmp.path().to_path_buf()]);
            assert!(!resolver.skill_names().contains(&"design-canvas"));
        }
    }

    /// Guard: the routing doctrine is the product (1C task 9) — if these
    /// lines drift out, the model loses the "when to use the canvas" rules.
    mod design_canvas_content {
        use super::*;

        /// Load the bundled skill through the real loader. Doubles as the
        /// YAML quoting guard: a colon in `description` unquoted would make
        /// `serde_yaml` reject the whole skill and silently cost the model
        /// the routing rules.
        ///
        /// The skill is written straight from the bundled constant, NOT via
        /// `materialize_builtin_skills` — that one no longer materializes
        /// the withdrawn design domain. These tests still guard the routing
        /// doctrine in case the domain comes back.
        fn load_bundled() -> SkillResolver {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("design-canvas");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("SKILL.md"), DESIGN_CANVAS_SKILL).unwrap();
            std::fs::write(dir.join("nodes.md"), DESIGN_CANVAS_NODES).unwrap();
            SkillResolver::from_dirs(&[tmp.path().to_path_buf()])
        }

        /// Content match that ignores wrapping: the SKILL.md is hard-wrapped,
        /// so a sentinel phrase must be free to straddle a line break.
        fn contains_rule(needle: &str) -> bool {
            let flatten = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
            flatten(DESIGN_CANVAS_SKILL).contains(&flatten(needle))
        }

        /// Same, against the on-demand vocabulary file.
        fn nodes_contain(needle: &str) -> bool {
            let flatten = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
            flatten(DESIGN_CANVAS_NODES).contains(&flatten(needle))
        }

        fn assert_rules(context: &str, needles: &[&str]) {
            for needle in needles {
                assert!(contains_rule(needle), "{context} missing: {needle}");
            }
        }

        #[test]
        fn bundled_skill_loads_and_is_model_visible() {
            let resolver = load_bundled();
            assert!(
                resolver.skill_names().contains(&"design-canvas"),
                "bundled skill must parse as design-canvas"
            );
            let catalog = render_catalog(&resolver).expect("catalog for a model-visible skill");
            assert!(
                catalog.contains("- design-canvas: "),
                "catalog entry missing: {catalog}"
            );
        }

        #[test]
        fn routing_rules_are_present() {
            assert_rules(
                "routing rule",
                &[
                    // 纯文字选择不起画布，走终端 picker
                    "ask with `ask_user`",
                    "Do NOT open the canvas",
                    // 开放式问题不是选择题
                    "is not a pick",
                    // 「长什么样」开画布
                    "Appearance questions",
                    // 判断困难宁开不省 + 理由是「不开错更贵」
                    "When unsure, open the canvas",
                    "Not opening is the more expensive mistake",
                    // 升降维不重新描述需求
                    "用图给我看",
                    "never make them restate the question",
                    // 画 mock 不用翻代码库——除非用户问的就是真实存在的页面
                    "A mock needs no codebase",
                ],
            );
        }

        /// The text half of the routing: a concept pick is a terminal picker,
        /// the answer lands this turn, and a skip is an answer too.
        #[test]
        fn concept_picks_land_in_the_terminal_picker() {
            assert_rules(
                "concept pick rule",
                &[
                    "`ask_user`",
                    "the answer is the tool result in this turn",
                    "A skip is an answer too",
                    "never re-ask it",
                    "One live question at a time",
                    "name the candidates first, then the picker",
                ],
            );
        }

        /// The model can look at what it sent. A `body_html` escape is always
        /// looked at (hand-written markup can overflow); a deterministic
        /// `screen` render is on demand. Both halves are load-bearing: without
        /// the first the browser tools sit unused, without the second every
        /// push costs a Chrome round trip.
        #[test]
        fn self_check_is_on_demand_and_looks_first() {
            assert_rules(
                "self-check rule",
                &[
                    "browser_screenshot",
                    // Hand-written HTML is always looked at before it ships
                    "A `body_html` escape: always look",
                    // Screen renders are deterministic — look on demand, not after every push
                    "on demand, not after every push",
                    "anything you would not bet on blind",
                    // Look, then fix, then show — never send the user to look
                    "look, then fix, then show",
                    // The loop is budgeted: a third measuring round is stalling,
                    // and every re-push re-asks a question the user may have answered
                    "one look, one fix, one confirming look",
                    "Only bring the user in when a decision is left",
                ],
            );
        }

        /// A reference is something to go see, not to remember.
        #[test]
        fn reference_material_is_looked_at_not_remembered() {
            assert_rules(
                "reference rule",
                &[
                    "go look before you propose anything",
                    "Never work from memory of what a product looks like",
                    // 没见过的参考物不要编
                    "ask where it lives rather than inventing one",
                ],
            );
        }

        /// Looking is half the job: the reference goes on the screen beside
        /// the candidates, and a page reference lands there via `save_to`.
        #[test]
        fn a_reference_can_be_shown_beside_the_candidates() {
            assert_rules(
                "reference patch rule",
                &[
                    "reference: { src, caption }",
                    "browser_screenshot",
                    "save_to",
                    "Caption it in the user's words",
                    "One image per screen",
                ],
            );
        }

        /// Version history is the host's surface. The model's part is the
        /// title, and not re-pushing what the user went back to look at.
        #[test]
        fn versions_are_the_hosts_and_looking_is_not_repushing() {
            assert_rules(
                "version rule",
                &[
                    "Every screen you push becomes a version",
                    "Nothing here is yours to build",
                    "Put the version in the title",
                    "not asking you to push it again",
                ],
            );
        }

        /// The decision record is the bridge into `/spec`: fixed headings, and
        /// a pick is only ever what the user actually chose — `(canvas pick)` or
        /// the `ask_user` result — so the record must not grow a rationale the
        /// user never gave.
        #[test]
        fn decision_record_is_shaped_for_the_next_step() {
            assert_rules(
                "decision record rule",
                &[
                    "notes/design-decisions.md",
                    "## What was decided",
                    "## Why",
                    "## What's still open",
                    "picked <label>",
                    "or from `ask_user`",
                    "never a rationale you invented after the fact",
                ],
            );
        }

        #[test]
        fn host_owns_waiting_screen_and_model_never_forces_a_browser() {
            assert_rules(
                "lifecycle rule",
                &[
                    "Continue in the terminal…", // the waiting screen is pushed by the host
                    "You never craft that screen",
                    "never retry `canvas_open` to force a browser open",
                    "(canvas pick)", // M2 answer prefix the model must recognize
                ],
            );
        }

        #[test]
        fn screen_composition_names_the_real_component_classes() {
            for needle in [".cards", ".mockup", ".split", ".placeholder", "body_html"] {
                assert!(nodes_contain(needle), "component class missing: {needle}");
            }
        }

        /// The law is judgment and stays in the core: never shrink the request
        /// to fit the vocabulary, and when you escape, the gap is recorded.
        /// The other direction is just as load-bearing — the vocabulary is
        /// what saves the user money, so a screen the kinds hold is not an
        /// escape candidate.
        #[test]
        fn never_downgrade_and_tag_the_escape() {
            assert_rules(
                "escape law",
                &[
                    "Never downgrade the request to fit the vocabulary",
                    "never shrink the request to make it fit",
                    "If a kind holds the shape the user described, `screen` is not optional",
                    "`escape: \"timeline\"`",
                    "the same tag showing up twice is the evidence",
                ],
            );
        }

        /// Progressive disclosure: the core is a lean judgment file that
        /// points at the vocabulary — with a path the model can actually
        /// resolve, since "beside this file" cost a session three tool calls
        /// of hunting — and the vocabulary carries the closed kind set. The
        /// core must also fit the skill tool's body budget:
        /// `MAX_SKILL_BODY_CHARS` (16_000) in agent-works truncates anything
        /// longer and costs the model the tail of the skill.
        #[test]
        fn the_core_is_lean_and_the_vocabulary_is_on_demand() {
            assert!(
                contains_rule("~/.phimint/skills/design-canvas/nodes.md"),
                "the core must point at the on-demand detail with a resolvable path"
            );
            // The budget is measured in characters, and a CRLF checkout adds
            // one character per line. The core sat four characters under the
            // limit — on a Windows runner, where the file lands with CRLF
            // endings, it was 309 over and the skill tool truncated the tail
            // (and the test failed). The check is therefore against the
            // worst case, and the file carries room to spare.
            const BUDGET: usize = 16_000;
            let chars = DESIGN_CANVAS_SKILL.chars().count();
            let crlf = DESIGN_CANVAS_SKILL.matches('\n').count();
            assert!(
                chars + crlf < BUDGET,
                "skill body is past the skill tool's truncation budget: {chars} (CRLF: {})",
                chars + crlf
            );
            // The closed vocabulary lives in the detail file — layout, chrome,
            // controls, data — not re-typed into the judgment core.
            for needle in [
                "phone_shell",
                "topbar",
                "tabbar",
                "toolbar",
                "dialog",
                "list_row",
                "switch",
                "segment",
                "table",
                "tree",
                "frost",
                "elevation",
                "emph",
                "content",
            ] {
                assert!(nodes_contain(needle), "vocabulary missing: {needle}");
            }
            // The core may name the kinds (that is coverage the model needs
            // before it decides the medium) but never their field tables.
            for needle in ["| kind | fields |", "frost 1–3", "chevron?"] {
                assert!(
                    !contains_rule(needle),
                    "the core is re-typing the field tables: {needle}"
                );
            }
        }
    }

    mod active_skills {
        use super::*;

        fn resolver_with(tmp: &Path, name: &str, body: &str) -> SkillResolver {
            let dir = tmp.join("skills").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("SKILL.md"),
                format!(
                    "---\nname: {name}\ndescription: fixture\nuser-invocable: true\n---\n\n{body}"
                ),
            )
            .unwrap();
            SkillResolver::from_dirs(&[tmp.join("skills")])
        }

        #[test]
        fn append_is_noop_when_list_empty() {
            let out = append_active_skills("base prompt", &[]);
            assert_eq!(out, "base prompt", "empty list must be byte-identical");
        }

        #[test]
        fn appended_section_demotes_h2_and_lists_every_entry() {
            let active = vec![
                ActiveSkillEntry {
                    name: "a".into(),
                    body: "## Inner\n\nbody a\n".into(),
                },
                ActiveSkillEntry {
                    name: "b".into(),
                    body: "plain body b\n".into(),
                },
            ];
            let out = append_active_skills("base", &active);
            assert!(out.starts_with("base"));
            assert!(out.contains(ACTIVE_SKILLS_HEADER));
            assert!(out.contains("### skill: a") && out.contains("### skill: b"));
            // Demoted: the baked body must not carry an H2 heading.
            assert!(out.contains("### Inner") && !out.contains("\n## Inner"));
        }

        #[test]
        fn append_active_skills_preserves_base_and_appends_section() {
            let tmp = tempfile::tempdir().unwrap();
            let resolver = resolver_with(tmp.path(), "s1", "body one");
            // The base is whatever the host composed at build time — here the
            // one composition point, in production the FULL build prompt
            // (catalog + tb suffix + CLAUDE.md + memory) captured from
            // `runtime().config().system_prompt`.
            let base = crate::agent::compose_system_prompt(
                &resolver,
                &crate::agent::faces::FaceProfile::face_default(),
            );
            let out = append_active_skills(
                &base,
                &[ActiveSkillEntry {
                    name: "s1".into(),
                    body: "body one".into(),
                }],
            );
            assert!(out.starts_with(&base), "base must be preserved verbatim");
            assert!(out.contains("## Active Skills"));
            assert!(out.contains("body one"));
        }

        #[test]
        fn active_skills_json_round_trips() {
            let tmp = tempfile::tempdir().unwrap();
            let active = vec![ActiveSkillEntry {
                name: "s1".into(),
                body: "body with \"quotes\" and\nnewlines".into(),
            }];
            save_active_skills(tmp.path(), &active).unwrap();
            assert_eq!(load_active_skills(tmp.path()), active);
        }

        /// Spec edge case: resume must re-bake from the STORED body — the
        /// SKILL.md may have been deleted (or edited) mid-session.
        #[test]
        fn resume_rebakes_from_stored_body_after_skill_file_deleted() {
            let tmp = tempfile::tempdir().unwrap();
            let _resolver = resolver_with(tmp.path(), "gone", "stored body survives");
            let active = vec![ActiveSkillEntry {
                name: "gone".into(),
                body: "stored body survives".into(),
            }];
            save_active_skills(tmp.path(), &active).unwrap();

            // The skill file disappears mid-session; a fresh resolver no
            // longer knows it.
            std::fs::remove_dir_all(tmp.path().join("skills").join("gone")).unwrap();
            let fresh_resolver = SkillResolver::from_dirs(&[tmp.path().join("skills")]);

            // agent_loop startup path: load + append to the pristine base.
            let loaded = load_active_skills(tmp.path());
            let base = crate::agent::compose_system_prompt(
                &fresh_resolver,
                &crate::agent::faces::FaceProfile::face_default(),
            );
            let prompt = append_active_skills(&base, &loaded);
            assert!(
                prompt.contains("## Active Skills") && prompt.contains("stored body survives"),
                "resume must re-bake from the stored body"
            );
        }

        /// Spec edge case: a corrupt active_skills.json falls back to an
        /// empty list — a fresh prompt, never a crash.
        #[test]
        fn corrupt_active_skills_json_loads_empty() {
            let tmp = tempfile::tempdir().unwrap();
            std::fs::write(tmp.path().join("active_skills.json"), "{not json").unwrap();
            assert!(load_active_skills(tmp.path()).is_empty());
        }
    }
}
