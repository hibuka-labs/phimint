//! Tests for the `/memory` command face (mirrors `model_command/tests.rs`:
//! direct handler calls on hermetic temp stores, no shell state).

use super::*;
use phi_agent::{MemoryLimits, Scope};

fn write_rowless(root: &std::path::Path, name: &str, description: &str) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(
        root.join(format!("{name}.md")),
        format!(
            "---\nname: {name}\ndescription: {description}\nmetadata:\n  type: project\n---\n\nbody\n"
        ),
    )
    .unwrap();
}

fn scenario_two(
    ws_root: &std::path::Path,
    user_root: &std::path::Path,
) -> (Arc<MemoryStore>, Arc<MemoryStore>, Arc<Scenario>) {
    let ws = Arc::new(MemoryStore::new(ws_root.to_path_buf(), "MEMORY.md"));
    let user = Arc::new(MemoryStore::new(user_root.to_path_buf(), "MEMORY.md"));
    let scenario = Arc::new(Scenario {
        workspace: Arc::clone(&ws),
        user: Some(Arc::clone(&user)),
        others: vec![],
    });
    (ws, user, scenario)
}

/// protects: `/memory gc` 对两 store 跑显式 apply（孤儿入快照、肥 hook 原地裁）
/// 并逐店打印一行回执（手动措辞「已整理」，不冒充自动触发）；
/// fails_when=只跑 workspace、漏印 user 回执、回执写成「已自动整理」、或只 dry-run
/// 不动盘；no_claim=回执其余文案（框架 one_line_receipt_manual 负责）。
#[test]
fn memory_gc_runs_explicit_apply_and_prints_receipts() {
    let dir = tempfile::tempdir().unwrap();
    let ws_root = dir.path().join("ws");
    let user_root = dir.path().join("user");
    let (ws, _user, scenario) = scenario_two(&ws_root, &user_root);
    ws.write_memory("keeper", "d", "project", "b", None)
        .unwrap();
    write_rowless(&ws_root, "orphan", "d");
    let long = "h".repeat(120);
    write_rowless(&ws_root, "fat", &long);
    write_rowless(&user_root, "user-orphan", "d");

    let text = handle_memory_command("/memory gc", &scenario).expect("gc answers");
    assert!(text.contains("this: memory: 已整理 — "), "{text}");
    assert!(text.contains("收 1 个孤儿"), "{text}");
    assert!(text.contains("点名 1 条肥 hook"), "{text}");
    assert!(text.contains("user: memory: 已整理 — "), "{text}");
    assert!(
        !text.contains("已自动整理"),
        "manual /memory gc must not claim an automatic run: {text}"
    );

    assert!(!ws_root.join("orphan.md").exists(), "orphan archived");
    assert!(ws_root.join(".snapshots").exists(), "snapshot taken");
    assert!(ws_root.join("keeper.md").exists());
    let fat_raw = std::fs::read_to_string(ws_root.join("fat.md")).unwrap();
    let desc = fat_raw
        .lines()
        .find(|l| l.starts_with("description:"))
        .expect("description line")
        .trim_start_matches("description: ");
    assert_eq!(desc.chars().count(), 80, "fat hook trimmed: {fat_raw}");
    assert!(
        fat_raw.contains(&long),
        "full hook preserved in body tail: {fat_raw}"
    );
    assert!(!user_root.join("user-orphan.md").exists());
    assert!(user_root.join(".snapshots").exists());
}

/// protects: 裸 `/memory` 打印两店健康行（真源投影字节 / 配置上限 / 条数 /
/// 阈值状态）；fails_when=少报一店、字节/条数与盘面不符、或缺阈值状态；
/// no_claim=文案措辞逐字。
#[test]
fn bare_memory_prints_health_line_for_each_store() {
    let dir = tempfile::tempdir().unwrap();
    let ws_root = dir.path().join("ws");
    let user_root = dir.path().join("user");
    let (ws, user, scenario) = scenario_two(&ws_root, &user_root);
    ws.write_memory("a", "d", "project", "b", None).unwrap();
    ws.write_memory("b", "d", "project", "b", None).unwrap();
    user.write_memory("u", "d", "user", "b", None).unwrap();

    let text = handle_memory_command("/memory", &scenario).expect("health answers");
    let ws_bytes = ws.render_index().unwrap().len();
    assert!(
        text.contains(&format!(
            "memory health — this: {ws_bytes}B / 10240B limit, 2 entries, under threshold (80% of 10240B)"
        )),
        "{text}"
    );
    let user_bytes = user.render_index().unwrap().len();
    assert!(
        text.contains(&format!(
            "memory health — user: {user_bytes}B / 10240B limit, 1 entry, under threshold (80% of 10240B)"
        )),
        "{text}"
    );
    assert!(
        text.contains(
            "under threshold (80% of 10240B); gc_runs=0 write_rejected=0 search_hits=0 demoted=0 revived=0"
        ),
        "health lines carry the §11 counter tail: {text}"
    );
}

/// protects: 裸 `/memory` 的指标尾随真实 store 事件变化（终态拒绝、gc 运行、
/// aging 降冷、冷命中复活/命中各有计数），且读取健康行本身只读不改计数；
/// fails_when=尾恒为 0、某类事件不落数、或健康行查询自己加数；
/// no_claim=其余健康行文案（上一测试钉）。
#[test]
fn health_line_metrics_tail_reflects_store_counters() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    let ws = Arc::new(MemoryStore::new(root.clone(), "MEMORY.md"));
    let scenario = Arc::new(Scenario {
        workspace: Arc::clone(&ws),
        user: None,
        others: vec![],
    });

    // Seed a memory, then rewrite its frontmatter to be stale (fast decay,
    // 400 days old) while keeping its index row.
    ws.write_memory("stale", "d", "project", "stale body marker", None)
        .unwrap();
    std::fs::write(
        root.join("stale.md"),
        "---\nname: stale\ndescription: d\nmetadata:\n  type: project\n  decay: fast\n  modified: 2020-01-01T00:00:00Z\n---\n\nstale body marker\n",
    )
    .unwrap();
    // One terminal rejection (over-long hook): write_rejected=1.
    let _ = ws
        .write_memory("bad", &"h".repeat(81), "project", "b", None)
        .unwrap();
    assert!(
        !root.join("bad.md").exists(),
        "rejected write persists nothing"
    );

    let before = handle_memory_command("/memory", &scenario).expect("health answers");
    assert!(
        before.contains("gc_runs=0 write_rejected=1 search_hits=0 demoted=0 revived=0"),
        "rejection reflected, other counters zero: {before}"
    );
    // Reading the health line is read-only: counters unchanged on a second read.
    let again = handle_memory_command("/memory", &scenario).expect("health answers");
    assert_eq!(before, again, "health line must not move counters");

    // `/memory gc`: gc_runs=1 and the aging sweep demotes the stale memory → demoted=1.
    let gc = handle_memory_command("/memory gc", &scenario).expect("gc answers");
    assert!(gc.contains("this: memory: 已整理"), "{gc}");
    // Cold search hit: search_hits=1, revived=1.
    let hits = scenario.search("stale body", &Scope::This, 10);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].revived, "cold hit must revive: {hits:?}");

    let after = handle_memory_command("/memory", &scenario).expect("health answers");
    assert!(
        after.contains("gc_runs=1 write_rejected=1 search_hits=1 demoted=1 revived=1"),
        "all five counters reflected in the tail: {after}"
    );
}

/// protects: 健康行的阈值状态在超阈值时如实报 over（启动自动 gc 会跑），且
/// 未配置随身店时只出一行；fails_when=超阈值仍报 under、或虚构 user 行；
/// no_claim=只读（不触发 gc，盘面不动）。
#[test]
fn health_line_reports_over_threshold_and_single_store() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    // One seeded row renders a 24B index: the write gate accepts it (<= 28B)
    // while the 80% auto threshold (22.4B) is already crossed.
    let limits = MemoryLimits {
        index_max_bytes: 28,
        gc_auto_threshold: 0.8,
        ..MemoryLimits::default()
    };
    let ws = Arc::new(MemoryStore::with_limits(root.clone(), "MEMORY.md", limits));
    ws.write_memory("note", "d", "project", "b", None).unwrap();
    let scenario = Arc::new(Scenario {
        workspace: ws,
        user: None,
        others: vec![],
    });

    let text = handle_memory_command("/memory", &scenario).expect("health answers");
    assert!(
        text.contains(
            "24B / 28B limit, 1 entry, over threshold (80% of 28B) — startup auto-gc runs"
        ),
        "{text}"
    );
    assert!(!text.contains("memory health — user:"), "{text}");
    assert!(
        !root.join(".snapshots").exists(),
        "health line must stay read-only"
    );
}

/// protects: 健康行的 disabled / 非法阈值两种状态如实呈现（不假装阈值生效）；
/// fails_when=enabled=false 或阈值越界时仍报 under/over；
/// no_claim=文案措辞。
#[test]
fn health_line_reports_disabled_and_invalid_threshold() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    let disabled = MemoryLimits {
        enabled: false,
        ..MemoryLimits::default()
    };
    let ws = Arc::new(MemoryStore::with_limits(
        root.clone(),
        "MEMORY.md",
        disabled,
    ));
    let scenario = Arc::new(Scenario {
        workspace: Arc::clone(&ws),
        user: None,
        others: vec![],
    });
    let text = handle_memory_command("/memory", &scenario).expect("health answers");
    assert!(text.contains("0 entries, disabled"), "{text}");

    let bad = MemoryLimits {
        gc_auto_threshold: 2.0,
        ..MemoryLimits::default()
    };
    let ws = Arc::new(MemoryStore::with_limits(root, "MEMORY.md", bad));
    let scenario = Arc::new(Scenario {
        workspace: ws,
        user: None,
        others: vec![],
    });
    let text = handle_memory_command("/memory", &scenario).expect("health answers");
    assert!(
        text.contains("out of 0.0..=1.0 — auto-gc disabled"),
        "{text}"
    );
}

/// protects: 裸 `/memory` 对不存在的 store 是纯只读（报 0 字节，不创建根目录）；
/// fails_when=健康行经 render_index 的 create_dir_all 在盘上建出空 memory 目录；
/// no_claim=空库状态文案。
#[test]
fn health_line_is_read_only_on_missing_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("missing");
    let scenario = Arc::new(Scenario {
        workspace: Arc::new(MemoryStore::new(root.clone(), "MEMORY.md")),
        user: None,
        others: vec![],
    });
    let text = handle_memory_command("/memory", &scenario).expect("health answers");
    assert!(
        text.contains("0B / 10240B limit, 0 entries, under threshold (80% of 10240B)"),
        "{text}"
    );
    assert!(
        !root.exists(),
        "bare /memory must not create the memory root: {}",
        root.display()
    );
}

/// protects: 未知子命令给用法提示（不静默当健康行/不吞成模型轮次），非
/// `/memory` 输入返回 None；fails_when=`/memory bogus` 被当作别的命令、或
/// `/memoryx` 被误匹配；no_claim=提示文案逐字。
#[test]
fn unknown_subcommand_prints_usage_and_non_memory_input_is_unhandled() {
    let dir = tempfile::tempdir().unwrap();
    let scenario = Arc::new(Scenario {
        workspace: Arc::new(MemoryStore::new(dir.path().join("ws"), "MEMORY.md")),
        user: None,
        others: vec![],
    });
    let text = handle_memory_command("/memory bogus", &scenario).expect("usage answers");
    assert!(text.contains("usage: /memory [gc]"), "{text}");
    assert!(
        text.contains("cold/"),
        "usage must mention the gc aging demotion: {text}"
    );
    assert!(text.contains("bogus"), "{text}");
    assert!(
        handle_memory_command("/memory gc extra", &scenario)
            .unwrap()
            .contains("usage: /memory [gc]")
    );
    assert!(handle_memory_command("/memoryx", &scenario).is_none());
    assert!(handle_memory_command("/model", &scenario).is_none());

    // Extra whitespace still resolves to the gc path.
    let text = handle_memory_command("  /memory   gc  ", &scenario).expect("gc answers");
    assert!(text.contains("this: memory:"), "{text}");
}

/// protects: 健康行对不可读索引如实报 unreadable（不 panic、不假装 0 字节正常）；
/// fails_when=根路径被文件占住时 `render_index` 错误冒成 panic 或吞成正常行；
/// no_claim=错误文案细节。
#[test]
fn health_line_reports_unreadable_index() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("not-a-dir");
    std::fs::write(&root, "a file where the memory dir should be").unwrap();
    let scenario = Arc::new(Scenario {
        workspace: Arc::new(MemoryStore::new(root, "MEMORY.md")),
        user: None,
        others: vec![],
    });
    let text = handle_memory_command("/memory", &scenario).expect("health answers");
    assert!(
        text.contains("memory health — this: 0 entries, index unreadable"),
        "{text}"
    );
}
