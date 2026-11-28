//! Tool display exceptions (display class) — phimint's side of the transcript's
//! presentation axis (design §2).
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

use phi_agent_tui::ToolDisplay;

/// 调用行隐藏的工具（结果行默认留下）。
pub const HIDE_CALLS: &[&str] = &[
    // 只reads/search/structure/diagnostics: the call is process
    "read_file",
    "search_content",
    "repo_map",
    "diagnostics",
    "memory_read",
    "notes_read_file",
    "read_image",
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
    "activate_tool",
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
            "notes_write_file",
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
            "search_content",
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
            "activate_tool",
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
            "search_content",
            "repo_map",
            "spawn_agent",
            "activate_tool",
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
}
