//! Tool display exceptions (display class) — phimint's side of the transcript's
//! presentation axis (design §2).
//!
//! This module is the classification table (I 域 §3.6): one table, two axes —
//! display tier (the two lists below) and purpose tier (the two lists further
//! down). The C 域 purpose injection and the I 域 display grading both read
//! this file; there is no second table.
//!
//! Default = show everything, exactly as the transcript always has: both the
//! call row and the result row. These two lists are the exception switches,
//! set independently (a tool can be in either, both, or neither):
//!
//! - [`HIDE_CALLS`] — 调用行status-bar only。判刀：调用是过程（读/搜索/扇出）。
//! - [`HIDE_RESULTS`] — 结果行也不占屏。判刀：the result head only restates the act
//!   （「read x」「listed N files」），不带发现。
//!
//! 留下的结果行 = 发现：「found N matches (pattern)」「repo map (…)」、
//! 派单回执。新工具：switch a side off by listing the tool，什么都不加 = 两行都显示。
//! this is a display concept, not a tool-behavior class: the code holds no read/write semantics。

use agent_base::PurposePolicy;
use phi_agent_tui::ToolDisplay;

/// 调用行隐藏的工具（结果行默认留下）。
pub const HIDE_CALLS: &[&str] = &[
    // 只reads/search/structure/diagnostics: the call is process
    "read_file",
    "search",
    "repo_map",
    "diagnostics",
    "memory_read",
    "notes_read",
    "view_image",
    "task_output",
    "history",
    "history_read_item",
    "history_search_contents",
    // trivial queries
    "list_files",
    "list_agents",
    "current_model",
    "memory_list",
    "history_list_items",
    "history_list_windows",
    // browser reads
    "browser_screenshot",
    "browser_snapshot",
    "browser_get_markdown",
    "browser_extract_content",
    "browser_read_links",
    "browser_tab_list",
    // plumbing bookkeeping
    "tool_search",
    // fan-out dispatch (task panel and ledger rows are separate)
    "spawn_agent",
    "send_message",
    "followup_task",
];

/// Result rows that also hide (user decision 2026-11-28: 调用隐藏 ⇒ 结果
/// 也隐藏). The finding rows ("found N matches", "repo map …") are the
/// tool's evidence layer, and the screen keeps only the conclusion layer
/// (the model's thinking and prose) plus writes/execution — evidence stays
/// one `/audit` away. The two switches stay independent in the framework:
/// splitting a class of result back out is a one-line list edit.
pub const HIDE_RESULTS: &[&str] = HIDE_CALLS;

/// The table the shell consults at commit time.
pub const TOOL_DISPLAY: ToolDisplay = ToolDisplay {
    hide_calls: HIDE_CALLS,
    hide_results: HIDE_RESULTS,
};

/// `--verbose` startup mode: no exceptions at all — every call and result
/// row draws (the pre-hiding look). Empty lists are the framework's own
/// "show everything" default; this names it at the product switch site.
pub const VERBOSE: ToolDisplay = ToolDisplay {
    hide_calls: &[],
    hide_results: &[],
};

// ── Purpose column (C 域 §3.1): does a call declare `purpose`? ─────────
//
// Three verdicts (B-3 案一, 2026-12-04 — this column was two lists before):
// 判刀：purpose 是给「看不见意图」的操作用的——shell/委派/装代码/杀活先说
// 目的（降乱调、可判责）；文件写类的意图在 diff 与 consent 弹窗里本可见，
// purpose 只作自愿通道（缺省记 "unstated"，不罚不拦）；只读/琐碎查询不注。
// The kernel injects at the definition throat (agent-base
// `render_tool_definition`); this table is the verdict.
//
// The desktop-class surfaces (phi-ns) are deliberately absent from all
// lists: unlisted tools fail safe to required (I 域 §3.6「新工具默认全显 +
// purpose 必填」), which is exactly the verdict for 动机器 tools — and for
// MCP / plugin tools whose names arrive at runtime. `decompose` /
// `followup_task` ride that fail-safe too (delegation class, non-wire).

/// Heavy calls whose intent is invisible before they run — the call must
/// say why. Exactly the four wire heavy ops (B-3 案一): shell (largest blast
/// radius), delegation (costs money), plugin mount (installs executable
/// code), kill (someone else's work).
pub const PURPOSE_REQUIRED: &[&str] = &[
    // execution — a command could do anything
    "execute_command",
    // delegation — dispatched work spends money and time
    "spawn_agent",
    // plugin mount — installs executable code
    "tool_register",
    // kill — ends someone else's work
    "task_cancel",
];

/// Writes whose intent is already visible (the diff, the cell code, the
/// consent dialog) — `purpose` rides as a voluntary channel (optional
/// property, never demanded). A call that skips it audits as "unstated".
pub const PURPOSE_OPTIONAL: &[&str] = &[
    // file mutation — the diff is the intent
    "write_file",
    "edit_file",
    // self-notes are still writes
    "memory_write",
    "memory_delete",
    "notes_write",
    "notes_append_to_file",
    // planning / task panel
    "update_plan",
    "task_input",
    // execution whose payload IS the intent (the check)
    "verify",
    // sub-agent lifecycle — the message content is the intent; closing
    // tidies up (`task_cancel` is the killer, and it stays required)
    "send_message",
    "close_agent",
    // browser driving (light ops; the face is being withdrawn to the
    // plugin layer — tool-adjustment-design §2.6)
    "browser_navigate",
    "browser_click",
    "browser_hover",
    "browser_input_fill",
    "browser_press_key",
    "browser_scroll",
    "browser_select",
    "browser_wait",
    "browser_go_back",
    "browser_go_forward",
    "browser_new_tab",
    "browser_switch_tab",
    "browser_close_tab",
    "browser_close",
    "browser_restart",
    "browser_evaluate",
    // canvas renders machine-side state — the render is the intent
    "canvas_open",
    "canvas_push",
    "canvas_close",
];

/// Reads / trivial queries — zero injection (the model already says what it
/// is looking for, and these ride every other turn) — plus tools that carry
/// their label some other way (`code_cell`: inside the cell).
pub const PURPOSE_EXEMPT: &[&str] = &[
    // reads / searches / structure
    "read_file",
    "search",
    "repo_map",
    "diagnostics",
    "view_image",
    "memory_read",
    "notes_read",
    // history reads
    "history",
    "history_read_item",
    "history_search_contents",
    "history_list_items",
    "history_list_windows",
    // trivial queries
    "list_files",
    "list_agents",
    "current_model",
    "memory_list",
    "task_output",
    // browser reads
    "browser_screenshot",
    "browser_snapshot",
    "browser_get_markdown",
    "browser_extract_content",
    "browser_read_links",
    "browser_tab_list",
    // plumbing / interaction
    "tool_search",
    "skill",
    "ask_user",
    // code_cell — the label lives inside the cell (per-cell `purpose`, the
    // 2026-12-18 merge): one intent slot on the wire, not two. An injected
    // call-level purpose here is exactly the mis-slot this merge retired.
    "code_cell",
];

/// The verdict carrier for the kernel's injection throat: three explicit
/// columns, unlisted = fail-safe required (a new tool mutates until it is
/// explicitly downgraded in this table).
pub fn purpose_policy() -> PurposePolicy {
    PurposePolicy::new(PURPOSE_REQUIRED, PURPOSE_OPTIONAL, PURPOSE_EXEMPT, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// protects: the 判档 decisions are pinned — execution and writes show
    /// both rows; every hidden-call tool hides its result too (user decision
    /// 2026-11-28: the screen keeps the conclusion layer only). fails_when:
    /// a regrade lands without a decision. no_claim: tools outside these
    /// exemplars.
    #[test]
    fn the_taxonomy_is_pinned() {
        // writes/executions: both rows show (unlisted)
        for tool in [
            "execute_command",
            "code_cell",
            "write_file",
            "edit_file",
            "memory_write",
            "notes_write",
            "memory_delete",
            "close_agent",
            "verify",
            "browser_navigate",
        ] {
            assert!(!TOOL_DISPLAY.hides_call(tool), "{tool} call shows");
            assert!(!TOOL_DISPLAY.hides_result(tool), "{tool} result shows");
        }
        // findings: both rows hide too (the evidence layer lives behind
        // /audit; the screen keeps the conclusion layer)
        for tool in [
            "search",
            "history_search_contents",
            "repo_map",
            "diagnostics",
            "spawn_agent",
        ] {
            assert!(TOOL_DISPLAY.hides_call(tool), "{tool} call hides");
            assert!(TOOL_DISPLAY.hides_result(tool), "{tool} result hides too");
        }
        // process summaries: both rows hide (the status bar still rolls)
        for tool in [
            "read_file",
            "list_files",
            "memory_read",
            "task_output",
            "browser_snapshot",
            "current_model",
            "tool_search",
        ] {
            assert!(TOOL_DISPLAY.hides_call(tool), "{tool} call hides");
            assert!(TOOL_DISPLAY.hides_result(tool), "{tool} result hides");
        }
    }

    /// protects: an unlisted tool shows both rows (design §2 fail-safe:
    /// prefer showing over silently dropping — hiding is the explicit exception). fails_when: an
    /// unknown tool silently disappears from the transcript.
    #[test]
    fn unlisted_tools_show_whole() {
        let tool = "some_plugin_from_the_socket";
        assert!(!TOOL_DISPLAY.hides_call(tool));
        assert!(!TOOL_DISPLAY.hides_result(tool));
    }

    /// protects: `--verbose` really means nothing hides — the tools the
    /// default table drops draw both rows under [`VERBOSE`] (the pre-hiding
    /// look). fails_when: a hidden tool stays hidden in verbose mode.
    /// no_claim: the runtime wiring (main.rs picks the table).
    #[test]
    fn verbose_mode_hides_nothing() {
        for tool in [
            "read_file",
            "search",
            "repo_map",
            "spawn_agent",
            "tool_search",
            "task_output",
        ] {
            assert!(!VERBOSE.hides_call(tool), "{tool} call shows in verbose");
            assert!(
                !VERBOSE.hides_result(tool),
                "{tool} result shows in verbose"
            );
        }
    }

    /// protects: the lists are plain data with no duplicates — they are the
    /// product's config surface (「switch a side off by listing the tool」).
    /// fails_when: a copy-paste duplicates a name in one list.
    #[test]
    fn the_exception_lists_are_clean_data() {
        for (name, list) in [("calls", HIDE_CALLS), ("results", HIDE_RESULTS)] {
            let mut seen = std::collections::HashSet::new();
            for tool in list {
                assert!(seen.insert(*tool), "duplicate in {name}: {tool}");
            }
        }
    }

    /// protects: the purpose column is one table with the display column —
    /// a tool gets exactly one verdict per axis, no name lands in both
    /// columns, and no list carries a duplicate. fails_when: a regrade
    /// leaves a name in both columns (contradictory wire) or duplicates one.
    #[test]
    fn the_purpose_column_is_clean_data() {
        let mut seen = std::collections::HashSet::new();
        for tool in PURPOSE_REQUIRED
            .iter()
            .chain(PURPOSE_OPTIONAL.iter())
            .chain(PURPOSE_EXEMPT.iter())
        {
            assert!(seen.insert(*tool), "duplicate purpose verdict: {tool}");
        }
    }

    /// protects: the required tier is exactly the four heavy ops (B-3 case
    /// one, 2026-12-04): shell / delegation / plugin mount / kill declare
    /// AND demand purpose. fails_when: a light op sneaks back into the
    /// demanded column (the over-required state this regrade exists to end).
    /// no_claim: that these are all the heavy ops there are (unlisted tools
    /// fail safe).
    #[test]
    fn the_required_tier_is_the_four_heavy_ops() {
        let policy = purpose_policy();
        for tool in [
            "execute_command",
            "spawn_agent",
            "tool_register",
            "task_cancel",
        ] {
            assert!(
                PURPOSE_REQUIRED.contains(&tool),
                "{tool} must be listed as required"
            );
            assert!(policy.requires_purpose(tool), "{tool} must demand purpose");
        }
        assert_eq!(
            PURPOSE_REQUIRED.len(),
            4,
            "B-3 case one pins the demanded column at four"
        );
    }

    /// protects: the optional tier declares without demanding -- the write
    /// whose intent is visible keeps the voluntary channel (property on the
    /// wire) but a purposeless call stays schema-legal. fails_when: a
    /// downgraded write silently loses its channel (it would be the exempt
    /// tier) or regains the demand (it would be the required tier).
    #[test]
    fn the_optional_tier_declares_without_demanding() {
        let policy = purpose_policy();
        for tool in [
            "write_file",
            "edit_file",
            "verify",
            "memory_write",
            "notes_write",
            "update_plan",
            "task_input",
            "send_message",
            "close_agent",
            "browser_navigate",
            "canvas_push",
        ] {
            assert!(
                PURPOSE_OPTIONAL.contains(&tool),
                "{tool} must be listed as optional"
            );
            assert!(
                policy.declares_purpose(tool),
                "{tool} must keep the voluntary channel"
            );
            assert!(
                !policy.requires_purpose(tool),
                "{tool} must not demand purpose"
            );
        }
    }

    /// protects: code_cell's merged face (2026-12-18) — the label lives inside
    /// the cell (`purpose` per cell), so the injected call-level channel
    /// retires and the wire carries exactly one intent slot. fails_when:
    /// code_cell regains an injected purpose (two slots again) or leaves the
    /// table (the fail-safe would then demand one).
    #[test]
    fn code_cell_declares_no_call_level_purpose() {
        let policy = purpose_policy();
        assert!(
            PURPOSE_EXEMPT.contains(&"code_cell"),
            "the merged face retires the injected channel"
        );
        assert!(
            !policy.declares_purpose("code_cell"),
            "one intent slot on the wire: the cell's own"
        );
    }

    /// protects: the exempt tier is pinned -- zero injection on the read
    /// column (the cost half of the Claude Code shape). fails_when: a read
    /// tool starts carrying purpose. no_claim: which reads exist.
    #[test]
    fn read_class_verdicts_are_pinned() {
        let policy = purpose_policy();
        for tool in [
            "read_file",
            "search",
            "repo_map",
            "diagnostics",
            "memory_read",
            "list_files",
            "browser_snapshot",
            "tool_search",
            "ask_user",
        ] {
            assert!(
                PURPOSE_EXEMPT.contains(&tool),
                "{tool} must be listed as exempt"
            );
            assert!(
                !policy.declares_purpose(tool),
                "{tool} must not carry purpose at all"
            );
        }
    }

    /// protects: the fail-safe (I domain 3.6) -- a tool this table has never
    /// seen (a new plugin, an MCP proxy, the desktop-class surfaces, and the
    /// non-wire delegation tools `decompose`/`followup_task`) is a write
    /// until explicitly downgraded: over-cover rather than silently miss.
    /// fails_when: an unlisted tool escapes the purpose requirement.
    #[test]
    fn unlisted_tools_fail_safe_to_required() {
        let policy = purpose_policy();
        for tool in [
            "some_plugin_from_the_socket",
            "desk_move_pointer",
            "decompose",
            "followup_task",
        ] {
            assert!(policy.requires_purpose(tool), "{tool} must fail safe");
        }
    }
}
