//! AGENTS.md instruction-file support (notes/competitor-improve/F-ecosystem.md
//! §3.1): the scan list carries `[CLAUDE.md, AGENTS.md]` at every level, both
//! names load side by side, same-content files dedup to one section, and every
//! section names its source. The fixture runs here go through the real
//! `build()` — the assertion surface is the system prompt the LLM receives.

use super::super::instructions::agent_instructions_paths;
use super::support::system_prompts_received_in;

#[test]
fn instruction_scan_carries_both_names_at_every_level() {
    // 层级同权: AGENTS.md must mirror CLAUDE.md through the SAME function at
    // every scan level (user-level, project .claude/, project root) — one
    // list, one order, no separate scan path.
    let ws = std::path::Path::new("/tmp/phimint-instruction-fixture");
    let home = crate::paths::home_dir();
    assert_eq!(
        agent_instructions_paths(ws),
        vec![
            home.join(".claude").join("CLAUDE.md"),
            home.join(".claude").join("AGENTS.md"),
            ws.join(".claude").join("CLAUDE.md"),
            ws.join(".claude").join("AGENTS.md"),
            ws.join("CLAUDE.md"),
            ws.join("AGENTS.md"),
        ],
        "AGENTS.md must ride every CLAUDE.md scan level, same function, same order"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agents_md_alone_enters_the_system_prompt() {
    let ws = tempfile::tempdir().unwrap();
    std::fs::write(
        ws.path().join("AGENTS.md"),
        "AGENTS-ONLY-MARKER-3f1c: keep the lights on.",
    )
    .unwrap();

    let prompts = system_prompts_received_in(ws.path(), vec![ws.path().join("skills")]).await;
    let prompt = &prompts[0];
    assert!(
        prompt.contains("AGENTS-ONLY-MARKER-3f1c"),
        "a directory with only AGENTS.md must inject its content; got: {prompt}"
    );
    assert!(
        prompt.contains("<!-- source: AGENTS.md -->"),
        "every instruction section must name its source file; got: {prompt}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agents_md_and_claude_md_coexist_at_every_project_level() {
    // 同目录并存 = 都加载 (no override between the names), and both names
    // load at the .claude/ level exactly like the root level.
    let ws = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join(".claude")).unwrap();
    std::fs::write(
        ws.path().join("AGENTS.md"),
        "ROOT-AGENTS-MARKER-9a41: cross-tool convention.",
    )
    .unwrap();
    std::fs::write(
        ws.path().join("CLAUDE.md"),
        "ROOT-CLAUDE-MARKER-9a41: product convention.",
    )
    .unwrap();
    std::fs::write(
        ws.path().join(".claude/AGENTS.md"),
        "DOT-AGENTS-MARKER-9a41: project cross-tool convention.",
    )
    .unwrap();
    std::fs::write(
        ws.path().join(".claude/CLAUDE.md"),
        "DOT-CLAUDE-MARKER-9a41: project product convention.",
    )
    .unwrap();

    let prompts = system_prompts_received_in(ws.path(), vec![ws.path().join("skills")]).await;
    let prompt = &prompts[0];
    for marker in [
        "ROOT-AGENTS-MARKER-9a41",
        "ROOT-CLAUDE-MARKER-9a41",
        "DOT-AGENTS-MARKER-9a41",
        "DOT-CLAUDE-MARKER-9a41",
    ] {
        assert!(
            prompt.contains(marker),
            "coexisting instruction files must all load; missing {marker} in: {prompt}"
        );
    }
    assert!(prompt.contains("<!-- source: AGENTS.md -->"));
    assert!(prompt.contains("<!-- source: CLAUDE.md -->"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_content_instruction_files_inject_once() {
    // Content-level dedup: a copied/symlinked pair must not inject twice.
    let ws = tempfile::tempdir().unwrap();
    let body = "DEDUP-MARKER-7b2e: one rule, one injection.";
    std::fs::write(ws.path().join("AGENTS.md"), body).unwrap();
    std::fs::write(ws.path().join("CLAUDE.md"), body).unwrap();

    let prompts = system_prompts_received_in(ws.path(), vec![ws.path().join("skills")]).await;
    let prompt = &prompts[0];
    assert_eq!(
        prompt.matches("DEDUP-MARKER-7b2e").count(),
        1,
        "same-content instruction files must dedup to one section; got: {prompt}"
    );
}
