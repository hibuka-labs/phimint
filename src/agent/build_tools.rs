//! Tool-face registration and the retired-name fold table — split out of
//! `build.rs` under the 1000-line rule. One responsibility: which tools land
//! on the builder, which names the wire folds, and which names stay deferred
//! marks. The assembly order and everything else stays in `build.rs`.

use std::collections::HashMap;
use std::sync::Arc;

use phi_agent::AgentBuilder;
use phi_agent::Tool;

use crate::agent::faces::FaceProfile;

/// The write-path tool registrations ("profile 含则注册"): a name the
/// profile does not carry never registers — `trim_to_face` in `build.rs` is
/// the belt for the names phi-agent's base builder registers unconditionally
/// (`UpdatePlan`, `ViewImage`).
///
/// Builder-style handle list (same convention as `build()`: a params struct
/// is a post-release refactor).
#[allow(clippy::too_many_arguments)]
pub(super) fn register_face_tools(
    builder: AgentBuilder,
    profile: &Arc<FaceProfile>,
    shell_timeout_ms: u64,
    bg_registry: &Arc<phi_kernel_tools::background_shell::BackgroundTaskRegistry>,
    spill_sink: &Arc<super::spill::HubSpillSink>,
    workspace_root: &std::path::Path,
    skill_resolver: &Arc<crate::shell::skills::SkillResolver>,
    skill_telemetry: &Arc<crate::shell::skills::SkillTelemetry>,
    eval_guard: bool,
) -> AgentBuilder {
    let mut face_tools: Vec<Arc<dyn Tool>> = Vec::new();
    if profile.has("Shell") {
        face_tools.push(Arc::new(
            phi_agent::LocalShellTool::new(shell_timeout_ms)
                .with_registry(bg_registry.clone())
                .with_spill(spill_sink.clone()),
        ));
    }
    if profile.has("RepoMap") {
        face_tools.push(Arc::new(crate::tools::repomap::RepoMapTool::new(
            workspace_root.to_path_buf(),
        )));
    }
    // web_fetch (D2, tool-adjustment-design §2.6): the reading half of the
    // web trio — deferred like the rest of the web family. `--eval-guard`
    // builds it with the evaluation host blocklist; off = the shipped tool.
    if profile.has("WebFetch") {
        face_tools.push(Arc::new(
            crate::tools::web_fetch::WebFetchTool::new_with_eval_guard(eval_guard),
        ));
    }
    let mut builder = builder;
    for tool in face_tools {
        builder = builder.register_tool_arc(tool);
    }
    // The skill machinery mounts together: the `Skill` tool (skill-injection
    // D2, model-initiated body loader) plus the per-turn catalog refresh
    // (M3a — in-place swap of the catalog section before each LLM call). A
    // face without `Skill` gets neither: the tool would be trimmed below
    // anyway, but the middleware is not a tool and would keep recomposing a
    // catalog the face dropped.
    if profile.has("Skill") {
        builder = builder
            .register_tool(crate::shell::skills::SkillTool::new(
                Arc::clone(skill_resolver),
                Arc::clone(skill_telemetry),
            ))
            .middleware(crate::shell::skills::SkillCatalogRefreshMiddleware::new(
                Arc::clone(skill_resolver),
            ));
    }
    builder
}

/// Everything the profile puts outside `resident` gets its Deferred mark; the
/// opener reads the registry's shared catalog — every name with its exposure,
/// resident tools included — instead of a hand-fed candidate list. A hand-fed
/// list is how `Edit` once read as "not mountable" while it was mounted the
/// whole session (20261226_d7fc5a74).
pub(super) fn defer_profile_marks(builder: AgentBuilder, profile: &FaceProfile) -> AgentBuilder {
    let mut builder = builder;
    for name in profile
        .deferred()
        .iter()
        .map(|entry| entry.name.as_str())
        .chain(profile.triggered())
    {
        if builder.defer_tool(name).is_none() {
            // Not registered *yet* is fine — the mark holds and the shared
            // catalog fills in when a late registration lands (the memory
            // tools register inside `PhiAgent::build`). A roster entry that
            // never registers is a lie the pin tests catch, not this warn.
            tracing::debug!(tool = name, "deferred tool not registered yet");
        }
    }
    builder
}

/// The rename batch's migration story (tool-adjustment-design §3.8): a call
/// to a retired name fails naming its replacement.
pub(super) fn tool_renames() -> HashMap<String, String> {
    [
        ("activate_tool", "ToolSearch"),
        ("add_tool", "ToolRegister"),
        ("read_image", "ViewImage"),
        ("notes_read_file", "Notes"),
        ("notes_write_file", "Notes"),
        // 2026-12-21 PascalCase wave (old snake_case -> current name)
        ("tool_search", "ToolSearch"),
        ("ask_user", "AskUser"),
        ("view_image", "ViewImage"),
        ("send_message", "Agent"),
        ("close_agent", "Agent"),
        ("list_agents", "Agent"),
        ("spawn_agent", "Agent"),
        ("tool_register", "ToolRegister"),
        ("skill", "Skill"),
        ("repo_map", "RepoMap"),
        ("update_plan", "UpdatePlan"),
        ("notes_write", "Notes"),
        ("notes_read", "Notes"),
        ("web_fetch", "WebFetch"),
        ("history", "History"),
        ("write_handoff", "Notes"),
        ("list_files", "ListFiles"),
        ("memory_write", "Memory"),
        ("memory_list", "Memory"),
        ("memory_delete", "Memory"),
        // 2026-12-21 round 2: the four-agent / two-notes names fold into one
        // aggregate verb each. The three task folds left with the task trio's
        // retirement (shell-single-tool): a fold into a retired name is a
        // dead end.
        ("SpawnAgent", "Agent"),
        ("SendMessage", "Agent"),
        ("ListAgents", "Agent"),
        ("CloseAgent", "Agent"),
        ("NotesRead", "Notes"),
        ("NotesWrite", "Notes"),
        ("WriteHandoff", "Notes"),
        // Withdrawn / pre-PascalCase names (2026-12-31 sweep): every retired
        // wire name a model may still call folds to its LIVE replacement —
        // never into another retired name (the dead-end rule above).
        ("read_file", "Read"),
        ("edit_file", "Edit"),
        ("write_file", "Edit"),
        ("execute_command", "Shell"),
        ("code_cell", "Cell"),
        ("search_content", "Shell"),
        ("search", "Shell"),
        ("verify", "Edit"),
        ("followup_task", "Agent"),
    ]
    .into_iter()
    .map(|(old, new)| (old.to_string(), new.to_string()))
    .collect()
}
