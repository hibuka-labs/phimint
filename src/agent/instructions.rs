//! Agent-instruction file loading (`CLAUDE.md` / `AGENTS.md`): the scan
//! levels and the one-section load. Split out of `build.rs` — same
//! responsibility, one home (and `build.rs` belongs under 1000 lines).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The agent instruction files injected into the system prompt, lowest
/// priority first: `[CLAUDE.md, AGENTS.md]` at each of the three scan
/// levels (user-level `~/.claude/`, project-level `.claude/`, the project
/// root). AGENTS.md rides CLAUDE.md's scan rails exactly (F 域 #2,
/// notes/competitor-improve/F-ecosystem.md §3.1): same levels, same
/// weight — when both exist, both load; the names never override each
/// other (AGENTS.md = cross-tool conventions, CLAUDE.md = product-specific
/// ones).
///
/// Relative paths anchor at the workspace root — the process cwd after
/// `main`'s `set_current_dir`, so production reads are unchanged while
/// tests can point a fixture workspace at the scan.
pub(super) fn agent_instructions_paths(workspace_root: &Path) -> Vec<PathBuf> {
    let home = crate::paths::home_dir();
    let levels = [
        home.join(".claude"),           // user-level (lowest priority)
        workspace_root.join(".claude"), // project-level (.claude/)
        workspace_root.to_path_buf(),   // project root (highest priority)
    ];
    levels
        .iter()
        .flat_map(|dir| [dir.join("CLAUDE.md"), dir.join("AGENTS.md")])
        .collect()
}

/// Load the agent instruction files into one prompt section.
///
/// Record-keeping rules (both provenance, nothing more):
///
/// - **Content-level dedup** — a file whose trimmed content matches one
///   already collected is skipped, so a symlinked or copied pair cannot
///   inject the same instructions twice. First occurrence in scan order
///   wins.
/// - **Source label** — every section trails a `<!-- source: FILENAME -->`
///   comment, and every loaded (or skipped) file is logged, so the session
///   record can answer "who said this rule" (`AGENTS.md` / `CLAUDE.md`).
pub(super) fn load_agent_instructions(workspace_root: &Path) -> Option<String> {
    let mut sections = Vec::new();
    let mut seen: HashMap<String, String> = HashMap::new();

    for path in agent_instructions_paths(workspace_root) {
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let trimmed = content.trim();
        if trimmed.is_empty() {
            continue;
        }
        let source = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        if let Some(original) = seen.get(trimmed) {
            tracing::info!(
                source = %source,
                duplicate_of = %original,
                "skipping duplicate agent instruction file"
            );
            continue;
        }
        seen.insert(trimmed.to_string(), source.clone());
        tracing::info!(
            source = %source,
            chars = trimmed.len(),
            "loaded agent instruction file"
        );
        sections.push(format!("{trimmed}\n\n<!-- source: {source} -->"));
    }

    if sections.is_empty() {
        return None;
    }

    // Later scan entries (higher priority) appear first
    sections.reverse();
    Some(sections.join("\n\n---\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// protects: the scan rails are fixed — user level, then project
    /// level, then the project root, with `AGENTS.md` riding `CLAUDE.md`'s
    /// rails at each level. A level that drops out of the scan silently
    /// loses its instructions. fails_when: the order or the level set
    /// changes.
    #[test]
    fn the_instruction_paths_scan_three_levels_in_priority_order() {
        let root = std::path::Path::new("/tmp/phimint-instructions-scan");
        let paths = agent_instructions_paths(root);
        let home = crate::paths::home_dir();
        let expected = [
            home.join(".claude").join("CLAUDE.md"),
            home.join(".claude").join("AGENTS.md"),
            root.join(".claude").join("CLAUDE.md"),
            root.join(".claude").join("AGENTS.md"),
            root.join("CLAUDE.md"),
            root.join("AGENTS.md"),
        ];
        assert_eq!(paths, expected.to_vec());
    }

    /// protects: the loaded section keeps the provenance of every file and
    /// loads a copy only once — the same content under two names must not
    /// reach the model twice, and every section must say where it came
    /// from. fails_when: a duplicate slips through, or a section loses its
    /// source label.
    #[test]
    fn the_loaded_section_labels_its_source_and_drops_duplicates() {
        let dir = tempfile::tempdir().expect("tmpdir");
        let root = dir.path();
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::write(root.join("CLAUDE.md"), "shared body\n").unwrap();
        std::fs::write(root.join("AGENTS.md"), "shared body\n").unwrap();
        std::fs::write(root.join(".claude").join("CLAUDE.md"), "project body\n").unwrap();

        let text = load_agent_instructions(root).expect("instructions load");
        assert_eq!(
            text.matches("shared body").count(),
            1,
            "the same content under two names loads once"
        );
        assert!(
            text.contains("<!-- source: CLAUDE.md -->"),
            "every section names its source file"
        );
        assert!(text.contains("project body"));
        let root_at = text.find("shared body").expect("root section present");
        let project_at = text.find("project body").expect("project section present");
        assert!(
            root_at < project_at,
            "the higher-priority level comes first"
        );
    }
}
