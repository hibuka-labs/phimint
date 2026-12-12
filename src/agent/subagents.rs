use super::*;

/// The child tool face a spawn kind may hold — claw-code's
/// `allowed_tools_for_subagent` form (D 域 #17, design
/// `notes/competitor-improve/D-multi-agent.md` §3.2). The convergence rule:
/// 探查型 (read-only investigators) hold no mutating tool, hard; only
/// 执行型 (write workers) get the mutating set back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChildKind {
    ReadOnly,
    Write,
    Researcher,
    Coder,
    Reviewer,
    Tester,
}

impl ChildKind {
    /// The `ChildToolCapability::label()` string the framework resolves the
    /// whitelist map against. Keep these two in lockstep — the lookup is
    /// stringly-typed across the crate boundary.
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Write => "write",
            Self::Researcher => "preset:researcher",
            Self::Coder => "preset:coder",
            Self::Reviewer => "preset:reviewer",
            Self::Tester => "preset:tester",
        }
    }

    /// 执行型: the kinds that edit files / run commands.
    fn holds_writes(&self) -> bool {
        matches!(self, Self::Write | Self::Coder | Self::Tester)
    }
}

/// The mutating set (deployment knowledge, one source for three consumers):
/// the per-kind face filter below, `ControlConfig::write_tools` (the Manual
/// merge + the read-only nudge), and the framework's write exemption.
///
/// `task_input` and `verify` joined the write trio in the 2026-12-02 对表
/// audit: both execute side effects (a running shell's terminal; the project
/// build), so neither belongs to a read-only investigator — and today's
/// exclusion table alone let probes reach them.
pub(crate) fn mutating_tools() -> Vec<String> {
    [
        "write_file",
        "edit_file",
        "execute_command",
        "task_input",
        "verify",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// The child-visible roster — **explicit** (tool-adjustment-design §3.6,
/// 2026-12-05). A child has no `tool_search`, so every name it may hold
/// must be mounted for it; deriving that list from the root's live face made
/// the buckets a silent trap (the moment `history`/`notes_read`/`task_output`
/// moved into trigger/deferred buckets, exec children would have lost them).
/// The four look-back/verify tools are named here on purpose — they ride the
/// exec face even though the root mounts them on events.
///
/// **The roster may only promise tools the child delivery seam can hand
/// over** — `MultiAgentRuntime`'s `business_tools`, the build-time
/// `register_tool*` registrations children inherit. A promised name outside
/// that snapshot dies in the spawn whitelist validation ("resolves nowhere →
/// ToolNotFound") and no child is ever born (incident 20261210_3244686c:
/// 40 spawns, every one `Tool 'ask_user' not registered` — latent from the
/// roster's 2026-12-05 explicitness until the next real spawn). These
/// therefore stay OUT until their delivery exists:
///
/// - `ask_user`, `tool_register` — post-build root births (wire boot /
///   `main`); root-only by design (the picker seam; "a child must not grow
///   tools for itself");
/// - `spawn_agent`, `send_message`, `close_agent`, `list_agents` — the
///   multi-agent family is created on the parent post-build
///   (`setup_multi_agent`), never in the inheritance snapshot;
/// - `memory_write`, `memory_list`, `memory_delete` — registered through the
///   inner builder (`apply_memory_config`), bypassing `business_tools`.
///
/// The pin is `a_spawn_delivers_the_face_it_promises` (tests/child_spawn.rs):
/// to give a child one of these, make the seam deliver it first, then add
/// the name back.
///
/// The per-kind filter below still carves this source (the write-exemption
/// 对表 with `ControlConfig::write_tools` lives there and must not fork);
/// this table answers only "what may a child ever hold".
pub(crate) const CHILD_ROSTER_BASE: &[&str] = &[
    // read set
    "read_file",
    "list_files",
    "search",
    "repo_map",
    "view_image",
    // file mutation (write kinds only)
    "write_file",
    "edit_file",
    // execution (write kinds only, via the mutating set)
    "execute_command",
    // verify bucket — explicit (§3.6): children have no loader
    "verify",
    "diagnostics",
    // look-back and task I/O — explicit (§3.6)
    "history",
    "notes_read",
    "task_input",
    // barred outright below (notes write; the host seams) — listed so the
    // roster and `always_excluded_tools` argue in one place
    "notes_write",
    "task_cancel",
    "task_output",
    "tool_search",
    // planning + self-description
    "update_plan",
    "current_model",
    "skill",
    // web reading
    "web_fetch",
];

/// The roster a child may hold, as a value rather than a `const` slice.
///
/// `code_cell` rides the `code-exec` feature: without the engine nothing
/// registers that tool, and a roster naming it would make the delivery seam
/// fail the spawn ("Tool 'code_cell' not registered"). A `const` cannot carry
/// a `cfg`-dependent row, so the table is assembled at call time.
pub(crate) fn child_roster() -> Vec<&'static str> {
    let mut roster = CHILD_ROSTER_BASE.to_vec();
    #[cfg(feature = "code-exec")]
    {
        // Placed after the execution row for readability; order is not
        // semantically load-bearing (the per-kind filter works on sets).
        let at = roster
            .iter()
            .position(|t| *t == "execute_command")
            .map(|i| i + 1)
            .unwrap_or(roster.len());
        roster.insert(at, "code_cell");
    }
    roster
}

/// The per-kind positive face (claw-code `allowed_tools_for_subagent` form):
/// everything the child's spawn kind may hold out of [`child_roster`].
///
/// - 探查型 (`ReadOnly`/`Researcher`/`Reviewer`): roster minus the
///   always-excluded table minus the whole mutating set — 只读 with teeth.
/// - 执行型 (`Write`/`Coder`/`Tester`): the same, except the mutating set is
///   exempted from the table's entries (the framework's write exemption,
///   mirrored here so the face and the gate can never disagree).
///
/// `always_excluded` is the deployment's exclusion table (the same one
/// `MultiAgentConfig::child_excluded_tools` ships) — the face is derived from
/// it, which is the design's 对表: the two cannot drift apart.
pub(crate) fn allowed_tools_for_subagent(
    kind: ChildKind,
    roster: &[String],
    always_excluded: &[String],
) -> std::collections::BTreeSet<String> {
    let writes = mutating_tools();
    let exec = kind.holds_writes();
    roster
        .iter()
        .filter(|t| {
            if exec && writes.contains(t) {
                // The write exemption: a mutating tool is only barred by the
                // table when the kind is not allowed to write.
                return true;
            }
            !always_excluded.contains(t) && (exec || !writes.contains(t))
        })
        .cloned()
        .collect()
}

/// The single construction point for a sub-agent's multi-agent config (shared by build and tests).
///
/// D0 (fully opened after the 2026-09-20 acceptance run, T11): both modes
/// allow `tools: "write"` children. `has_policy` now only picks the
/// **permission mode**, no longer the write switch:
/// policy present → child writes go through the codex-style approval
/// delegation (agent-works resolves this on every spawn: policy with the
/// parent, or `DenyAllToolPolicy` when the parent carries none); no policy →
/// children write with full permission. With the live approval gate
/// (approval.rs) the policy is always installed, so production children are
/// always in delegation mode and follow the *live* approval mode: auto
/// auto-passes their calls, ask prompts, deny rejects. The `has_policy ==
/// false` branch stays as the guard for no-policy callers — never flip the
/// call-site argument to force it, `None` without a parent policy denies
/// every child tool. Default spawns (no tools argument) stay read-only in
/// both modes, pinned by `critical_default_spawn_children_get_no_write_tools`.
///
/// D3.1: `child_read_only` is explicitly off -- the nudge is left to the
/// framework's per-child rule (write sub-agents are no longer fed read-only
/// discipline; read-only ones are nudged via the resolved exclusion set).
///
/// eng-review finding 1: `notes_write` / `notes_append_to_file` are
/// mutating tools in business_tools and must be excluded explicitly (a
/// sub-agent must not pollute parent notes). `history.*` is read-only: kept.
///
/// The read pair rides every child kit (2026-11-01: the M3b face that cut
/// `read_file`/`list_files` when the kit carried `code_cell` is gone — a
/// child's menu mirrors the host's, both vehicles up, the prompt's dispatch
/// rule teaching the split). `code_cell` is never excluded on the tool road:
/// the read-only engine policy is the gate, not an exclusion entry.
pub(super) fn child_multi_agent_config(
    has_policy: bool,
    browser_tools: &[String],
    tool_output_cap: usize,
    withhold_threshold: usize,
) -> MultiAgentConfig {
    // One table, two consumers (the design's 对表): the registration gate and
    // the per-kind face manifest below both derive from it.
    let always_excluded = always_excluded_tools(browser_tools);
    let roster: Vec<String> = child_roster().iter().map(|s| (*s).to_string()).collect();
    let child_tool_whitelist = {
        let mut map = std::collections::BTreeMap::new();
        for kind in [
            ChildKind::ReadOnly,
            ChildKind::Write,
            ChildKind::Researcher,
            ChildKind::Coder,
            ChildKind::Reviewer,
            ChildKind::Tester,
        ] {
            map.insert(
                kind.label().to_string(),
                allowed_tools_for_subagent(kind, &roster, &always_excluded),
            );
        }
        map
    };
    MultiAgentConfig {
        // Sub-agent permission follows the approval mode (codex-style
        // delegation lives in agent-works): with a policy the child's calls
        // escalate to the parent's live gate; without one, full permission.
        child_permission_mode: if has_policy {
            ChildPermissionMode::None
        } else {
            ChildPermissionMode::Full
        },
        // D0 (T11, opened after the 2026-09-20 acceptance run): write
        // children enabled in both modes — ask delegates approvals
        // (verified on-device), auto writes with full permission
        // (consistent with its parent).
        allow_child_write: true,
        // Sub-agents are read-only investigators by default (read/search/report).
        // The hard gate is this exclusion table; write capability means write_tools
        // members are exempted from it (framework rule), so the table only lists tools no sub-agent should get.
        child_excluded_tools: always_excluded,
        // Sub-agents get a narrow slice; reasoning depth is capped to stop them running away (the deepseek-v4-pro lesson).
        child_reasoning_effort: Some(ReasoningEffort::Low),
        // Same §6.5 tool-output valve as root (2026-11-01: without this
        // children run valve-less — a child's 29k-char read sailed past the
        // root's 16k cap).
        child_max_tool_output_chars: Some(tool_output_cap),
        // 闸2 withhold threshold (C 域 §3.2) — same §-chain as the cap
        // above (扣留阈值与输出上限继承对齐): children negotiate like root.
        child_tool_output_withhold_threshold: Some(withhold_threshold),
        // D3.1: the global nudge is off; the per-child rule owns it.
        child_read_only: false,
        // Hang guard (S9.2): a stuck sub-agent is hard-stopped at the wall
        // below and its Error is pushed to the parent.
        control: ControlConfig {
            // Wall-clock backstop only (2026-11-21 用户拍板): the model
            // monitors its sub-agents via `list_agents` and stops a stuck one
            // with `close_agent` itself — this fires only when that fails.
            // 120 min: long enough for whole-repo analysis, short enough to
            // bound a runaway tool loop.
            task_timeout: Some(std::time::Duration::from_secs(120 * 60)),
            // The mutating set (D 域 #17): one source shared with the face
            // manifest, so the Manual merge and the read-only nudge classify
            // exactly what the per-kind faces do.
            write_tools: mutating_tools(),
            ..ControlConfig::default()
        },
        // D 域 #17: the per-kind positive face (claw-code form). The
        // registration gate selects exactly this set per spawn kind.
        child_tool_whitelist,
        ..MultiAgentConfig::default()
    }
}

/// The always-excluded table: tools NO sub-agent kind may hold — barred
/// outright, and the write exemption never brings them back. Everything here
/// either mutates parent state (notes) or is a host seam.
///
/// `tool_search` joined in the 2026-12-02 对表 audit: its `ToolActivation`
/// instance is SHARED with the host's registry, so a child's "load this
/// deferred tool" call flips the host's tool face — a mutation of the parent
/// from a leaf agent. The child's own engine mounts nothing on activation, so
/// it gained nothing from holding the opener.
///
/// `code_cell` is NOT here: sub-agent cells run in a resident session of
/// their own under a read-only policy — the audit seam refuses every write
/// (PEP 578 mediates `open` into ReadFs/WriteFs) — so cells ride the child
/// kit; the read-only engine policy is the gate, not an exclusion entry. The
/// read pair rides alongside them (both vehicles, host and child alike —
/// 2026-11-01).
///
/// Every browser tool stays with the parent, read-only child or write: the
/// suite drives one Chrome session behind one lock, so a sub-agent that
/// navigates or clicks would move the view out from under the parent's
/// self-check. None of them are in `write_tools`, so the write exemption does
/// not bring them back.
fn always_excluded_tools(browser_tools: &[String]) -> Vec<String> {
    let mut excluded = vec![
        "write_file".to_string(),
        "edit_file".to_string(),
        "execute_command".to_string(),
        "task_output".to_string(),
        "task_cancel".to_string(),
        "notes_write".to_string(),
        "notes_append_to_file".to_string(),
        "tool_search".to_string(),
    ];
    excluded.extend(browser_tools.iter().cloned());
    excluded
}

#[cfg(test)]
mod kind_face_tests {
    //! D 域 #17 (claw-code `allowed_tools_for_subagent` form): the per-kind
    //! child tool face. 探查型 (read_only / researcher / reviewer) is hard
    //! read-only; only 执行型 (write / coder / tester) gets the mutating set.

    use super::*;

    /// A miniature of phimint's business roster: read tools, the mutating
    /// set, and two always-excluded residents (notes write, host seam).
    fn roster() -> Vec<String> {
        [
            "read_file",
            "list_files",
            "search",
            "code_cell",
            "write_file",
            "edit_file",
            "execute_command",
            "task_input",
            "verify",
            "notes_write",
            "tool_search",
            "browser_click",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    fn always_excluded() -> Vec<String> {
        [
            "write_file",
            "edit_file",
            "execute_command",
            "notes_write",
            "notes_append_to_file",
            "tool_search",
            "browser_click",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    fn face(kind: ChildKind) -> std::collections::BTreeSet<String> {
        allowed_tools_for_subagent(kind, &roster(), &always_excluded())
    }

    /// Value: protects=探查型只读 — the convergence rule of D 域 #17 in its
    /// guard form (「探查型拿到写工具即红」). fails_when=any probe face holds
    /// any member of the mutating set (the negative probe below shows the
    /// assertion has teeth). why_new=the rule was policy prose before; this
    /// is its encoding point. seam=the face fn; no_claim=about tools the
    /// deployment has not classified (add them to `mutating_tools()`).
    #[test]
    fn probe_kinds_never_hold_a_mutating_tool() {
        for kind in [
            ChildKind::ReadOnly,
            ChildKind::Researcher,
            ChildKind::Reviewer,
        ] {
            let face = face(kind);
            for tool in mutating_tools() {
                assert!(
                    !face.contains(&tool),
                    "{} must never hold the mutating `{tool}`: {face:?}",
                    kind.label()
                );
            }
            assert!(
                !face.is_empty(),
                "a probe face is narrow, not empty: {:?}",
                kind.label()
            );
        }
    }

    /// Value: protects=执行型才给写 — the exec kinds add exactly the mutating
    /// set back (and still nothing the deployment excludes outright).
    /// fails_when=an exec face loses a mutating tool or sneaks in an
    /// always-excluded one. why_new=the pair is the convergence rule.
    /// seam=the face fn.
    #[test]
    fn exec_kinds_hold_the_write_set_but_no_always_excluded() {
        for kind in [ChildKind::Write, ChildKind::Coder, ChildKind::Tester] {
            let face = face(kind);
            for tool in mutating_tools() {
                assert!(
                    face.contains(&tool),
                    "{} is 执行型 and must hold `{tool}`: {face:?}",
                    kind.label()
                );
            }
            // The exemption is the write set — nothing else crosses.
            for tool in ["notes_write", "tool_search", "browser_click"] {
                assert!(
                    !face.contains(tool),
                    "{} must not hold the always-excluded `{tool}`: {face:?}",
                    kind.label()
                );
            }
        }
    }

    /// Value: protects=对表 — the manifest is derived from the deployment's
    /// exclusion table, so the two can never disagree about a resident the
    /// table already bars (the `tool_search` host seam is the audit
    /// finding this encodes). fails_when=a face leaks a table entry outside
    /// the write exemption. why_new=对表 is the design's instruction.
    /// seam=face ∩ table.
    #[test]
    fn faces_carry_no_always_excluded_resident() {
        for kind in [
            ChildKind::ReadOnly,
            ChildKind::Write,
            ChildKind::Researcher,
            ChildKind::Coder,
            ChildKind::Reviewer,
            ChildKind::Tester,
        ] {
            let face = face(kind);
            assert!(
                face.is_subset(&roster().into_iter().collect()),
                "{} face must stay inside the roster: {face:?}",
                kind.label()
            );
            for tool in always_excluded() {
                if mutating_tools().contains(&tool) {
                    continue; // exec exemption covers these (pinned above)
                }
                assert!(
                    !face.contains(&tool),
                    "{} face leaks always-excluded `{tool}`: {face:?}",
                    kind.label()
                );
            }
        }
    }

    /// Value: protects=the wire labels — the map keys must be exactly the
    /// capability labels the framework looks up (`ChildToolCapability::
    /// label()`), or every face silently misses and children fall back to the
    /// loose face. fails_when=a label typo or a missing kind.
    /// why_new=the lookup is stringly-typed across the crate boundary.
    /// seam=the label strings.
    #[test]
    fn every_spawn_kind_maps_to_its_capability_label() {
        let expected = [
            "read_only",
            "write",
            "preset:researcher",
            "preset:coder",
            "preset:reviewer",
            "preset:tester",
        ];
        let actual = [
            ChildKind::ReadOnly.label(),
            ChildKind::Write.label(),
            ChildKind::Researcher.label(),
            ChildKind::Coder.label(),
            ChildKind::Reviewer.label(),
            ChildKind::Tester.label(),
        ];
        assert_eq!(actual, expected);
    }

    /// Value: protects=one classification source — the face filter and the
    /// framework's Manual merge / read-only nudge consult the SAME mutating
    /// set (`ControlConfig::write_tools` is wired from `mutating_tools()`).
    /// fails_when=the two lists drift and a Manual deployment forgets to
    /// exclude `task_input`/`verify`. why_new=drift here is silent.
    /// seam=none.
    #[test]
    fn mutating_set_is_the_write_tools_source() {
        let cfg = child_multi_agent_config(true, &browser_names(), 16_000, 8_000);
        assert_eq!(cfg.control.write_tools, mutating_tools());
        assert!(mutating_tools().contains(&"execute_command".to_string()));
        assert!(mutating_tools().contains(&"task_input".to_string()));
        assert!(mutating_tools().contains(&"verify".to_string()));
    }

    /// Value: protects=the manifest shipping — every spawn kind must have a
    /// face in the config the runtime resolves against, or that kind falls
    /// back to the loose face and the convergence silently skips it.
    /// fails_when=the map misses a label. why_new=the map is the wire.
    /// seam=config field.
    #[test]
    fn the_config_ships_a_face_for_every_kind() {
        let cfg = child_multi_agent_config(true, &browser_names(), 16_000, 8_000);
        for label in [
            "read_only",
            "write",
            "preset:researcher",
            "preset:coder",
            "preset:reviewer",
            "preset:tester",
        ] {
            assert!(
                cfg.child_tool_whitelist.contains_key(label),
                "the config must ship a face for `{label}`: {:?}",
                cfg.child_tool_whitelist.keys().collect::<Vec<_>>()
            );
        }
    }

    /// Value: protects=the explicit child roster (tool-adjustment-design
    /// §3.6, 2026-12-05) — the four look-back/verify tools ride the exec face
    /// even though the root mounts them on events, and a child face is a
    /// pinned shape, not a runtime accident. fails_when=bucket moves strip
    /// the exec face or a face silently changes size. why_new=the roster is
    /// now an explicit table. seam=child_roster -> per-kind face.
    ///
    /// Gated on `code-exec`: the pinned counts include `code_cell`, so they
    /// describe the shipped build, not one with the engine compiled out.
    #[cfg(feature = "code-exec")]
    #[test]
    fn the_explicit_roster_pins_the_faces() {
        let exec = allowed_tools_for_subagent(
            ChildKind::Write,
            &child_roster()
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
            &always_excluded_tools(&[]),
        );
        for must in ["history", "notes_read", "verify", "diagnostics"] {
            assert!(
                exec.contains(must),
                "the exec face must explicitly hold `{must}`: {exec:?}"
            );
        }
        // The loader never crosses into a child (it has no meaning there) and
        // the look-back/verify four are pinned as a group.
        assert!(!exec.contains("tool_search"));
        assert_eq!(exec.len(), 18, "the exec face is a pinned shape: {exec:?}");
        let read = allowed_tools_for_subagent(
            ChildKind::ReadOnly,
            &child_roster()
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
            &always_excluded_tools(&[]),
        );
        assert_eq!(read.len(), 13, "the read face is a pinned shape: {read:?}");
        for must in ["history", "notes_read"] {
            assert!(
                read.contains(must),
                "the read face keeps look-back: `{must}` in {read:?}"
            );
        }
    }

    /// Browser tool names for the config fixture (the real caller passes the
    /// live face's names).
    fn browser_names() -> Vec<String> {
        vec!["browser_click".to_string()]
    }
}
