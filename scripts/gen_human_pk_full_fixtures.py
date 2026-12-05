#!/usr/bin/env python3
"""Generate the 12-task fixture pack for the human-pk full run.

One crate per task, each starting GREEN (tests pass) unless the task itself
is "make this failing test pass" — so a task never inherits another task's
red suite (the P0 fixture flaw). Files land under
notes/tools-improve/human-pk-full/fixtures/tNN/.
"""

import pathlib
import textwrap

ROOT = pathlib.Path(__file__).resolve().parents[1] / "notes" / "tools-improve" / "human-pk-full" / "fixtures"

CARGO = """[package]
name = "{name}"
version = "0.1.0"
edition = "2021"

[lib]
path = "src/lib.rs"
"""

TASKS = {}

# ── 简单档 ──────────────────────────────────────────────────────────────
TASKS["t01"] = dict(
    name="sums",
    files={"src/lib.rs": """
        //! Sum of 1..=n, with a bug the task asks to fix.

        /// Sum of the integers 1..=n inclusive.
        pub fn sum_to(n: u32) -> u32 {
            (1..n).sum()
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            #[test]
            fn sums_inclusive() {
                assert_eq!(sum_to(5), 15);
            }
        }
    """},
    task="这个 crate 里 sum_to 的实现有 off-by-one：文档说求 1..=n 的和，实现少算了一个。修好它，让 cargo test 全绿。不要改测试。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条：1 passed, 0 failed",
)

TASKS["t02"] = dict(
    name="modes",
    files={"src/lib.rs": """
        //! Most frequent value helpers.

        /// The most frequent value, or None on an empty slice.
        /// Ties resolve to the smallest value.
        pub fn mode(values: &[i32]) -> Option<i32> {
            if values.is_empty() {
                return None;
            }
            let mut best: Option<(i32, usize)> = None;
            for &v in values {
                let count = values.iter().filter(|x| **x == v).count();
                if best.is_none_or(|(_, c)| count > c) {
                    best = Some((v, count));
                }
            }
            best.map(|(v, _)| v)
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            #[test]
            fn mode_of_empty_is_none() {
                assert_eq!(mode(&[]), None);
            }
        }
    """},
    task="给 mode 函数补单元测试，加在现有 tests 模块里：空切片返回 None；全不相同的元素取较小值；出现次数相同取较小值；出现次数最多的明显胜出。改完 cargo test 全绿。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条：≥4 passed, 0 failed",
)

TASKS["t03"] = dict(
    name="durations",
    files={"src/lib.rs": """
        //! Duration text parsing.

        /// Parse a duration like "30s" into seconds.
        pub fn parse_duration(text: &str) -> u32 {
            let digits = text.trim().trim_end_matches('s');
            digits.parse().unwrap()
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            #[test]
            fn parses_seconds() {
                assert_eq!(parse_duration("30s"), 30);
            }
        }
    """},
    task="把 parse_duration 从 panic 改成返回 Result<u32, String>：合法输入返回 Ok，非法输入返回 Err（说明原因）。同步更新调用处和测试，cargo test 全绿，函数体内不允许留 unwrap。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条全绿，且 awk '/fn parse_duration/{f=1} f&&/^}$/{exit} f' src/lib.rs | grep -c unwrap 输出 0",
)

TASKS["t04"] = dict(
    name="retries",
    files={"src/lib.rs": """
        //! Retry policy.

        /// How many times a request is retried before giving up.
        /// The README promises three.
        pub const MAX_RETRIES: u32 = 5;

        #[cfg(test)]
        mod tests {
            use super::*;

            #[test]
            fn retries_are_capped_at_three() {
                assert_eq!(MAX_RETRIES, 3);
            }
        }
    """, "README.md": """
        # retries

        Requests are retried at most **three** times before the caller gives up.
    """},
    task="README 写明请求最多重试 3 次，实现里的 MAX_RETRIES 是 5。让实现与文档一致（改实现不改测试），cargo test 全绿。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条：1 passed, 0 failed，且 grep -q 'MAX_RETRIES: u32 = 3' src/lib.rs",
)

# ── 中等档 ──────────────────────────────────────────────────────────────
TASKS["t05"] = dict(
    name="shapes",
    files={
        "src/lib.rs": """
            //! Public surface: everything is re-exported from `math`.

            pub mod math;
            pub use math::ops::scale;
        """,
        "src/math/mod.rs": """
            pub mod ops;
        """,
        "src/math/ops.rs": """
            //! Geometry helpers.

            /// Scale a value by a factor.
            pub fn scale(value: f64, factor: f64) -> f64 {
                value * factor
            }
        """,
    },
    task="把 scale 函数从 src/math/ops.rs 挪到 src/math/scale.rs（新建该文件，math/mod.rs 里加 mod 声明）。crate 对外的公开路径不变（crate::scale 继续可用），cargo test 全绿。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条全绿，且 test -f src/math/scale.rs 且 grep -q 'fn scale' src/math/scale.rs 且 ! grep -q 'fn scale' src/math/ops.rs",
)

TASKS["t06"] = dict(
    name="bytes",
    files={"src/lib.rs": """
        //! Byte helpers.

        /// Reverse a byte slice in place.
        pub fn reverse_bytes(bytes: &mut [u8]) {
            let len = bytes.len();
            for i in 0..len {
                let j = len - 1 - i;
                bytes.swap(i, j);
            }
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            #[test]
            fn reverses_even_length() {
                let mut b = vec![1u8, 2, 3, 4];
                reverse_bytes(&mut b);
                assert_eq!(b, vec![4, 3, 2, 1]);
            }

            #[test]
            fn reverses_odd_length() {
                let mut b = vec![1u8, 2, 3];
                reverse_bytes(&mut b);
                assert_eq!(b, vec![3, 2, 1]);
            }
        }
    """},
    task="reverse_bytes 的实现有 bug（有测试挂着）。修好它，让 cargo test 全绿。不要改测试。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条：2 passed, 0 failed",
)

TASKS["t07"] = dict(
    name="slugs",
    files={"src/lib.rs": """
        //! Text helpers.

        /// Uppercase a string.
        pub fn shout(text: &str) -> String {
            text.to_uppercase()
        }
    """},
    task="给这个 crate 加一个 slugify 函数并导出：把字符串转成小写 slug——非字母数字的字符替换成单个连字符、首尾连字符去掉、结果为空时返回空串。同时给 slugify 补单元测试（至少 4 个用例：含空格、含标点、全大写、全是非字母数字）。cargo test 全绿。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条全绿，且 grep -q 'pub fn slugify' src/lib.rs 且测试数 ≥4",
)

TASKS["t08"] = dict(
    name="clips",
    files={"src/lib.rs": """
        //! Text clipping.

        /// Clip a string to at most `max` bytes.
        pub fn clip(text: &str, max: usize) -> String {
            if text.len() <= max {
                return text.to_string();
            }
            text[..max].to_string()
        }
    """},
    task="clip 现在按字节硬切，会把多字节字符切成乱码。改成按字符边界截断：结果不超过 max 字节，且末尾不能是半个字符；max 为 0 时返回空串。补测试覆盖这些情况，cargo test 全绿。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条全绿，且行为探针 checks/t08-semantics.rs 通过（不验实现手段——实现可选 char_indices/chars/is_char_boundary）",
)

# ── 复杂档 ──────────────────────────────────────────────────────────────
TASKS["t09"] = dict(
    name="ledger",
    files={
        "src/lib.rs": """
            //! A tiny ledger: store entries in, a report out.

            pub mod report;
            pub mod store;

            pub use report::Report;
            pub use store::Entry;
        """,
        "src/store.rs": """
            //! In-memory entries.

            /// One ledger entry.
            #[derive(Clone, Debug, PartialEq)]
            pub struct Entry {
                pub label: String,
                pub cents: i64,
            }

            /// A set of entries.
            #[derive(Default, Debug)]
            pub struct Store {
                pub entries: Vec<Entry>,
            }

            impl Store {
                /// Add an entry.
                pub fn add(&mut self, label: &str, cents: i64) {
                    self.entries.push(Entry {
                        label: label.to_string(),
                        cents,
                    });
                }
            }
        """,
        "src/report.rs": """
            //! Reports over a store.

            use crate::store::Store;

            /// A summary of a store.
            #[derive(Debug, PartialEq)]
            pub struct Report {
                pub total_cents: i64,
                pub count: usize,
            }
        """,
    },
    task="在 src/report.rs 里实现 Report::from_store(&Store) -> Report：total_cents 是所有 entry 的 cents 之和，count 是 entry 条数；空 store 返回 total_cents=0、count=0。再实现 Report 的 Display（格式形如 \"3 entries, 1200 cents\"），并补单元测试（空 store、多个 entry、负数金额）。cargo test 全绿。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条全绿，且 grep -q 'fn from_store' src/report.rs 且 grep -q 'impl.*Display' src/report.rs",
)

TASKS["t10"] = dict(
    name="backoff",
    files={
        "src/lib.rs": """
            //! Public surface.

            pub mod backoff;
            pub mod client;
        """,
        "src/backoff.rs": """
            //! Retry with exponential backoff.
        """,
        "src/client.rs": """
            //! A tiny client.
        """,
    },
    task="三步走，同一个目标：① 在 src/backoff.rs 实现 pub fn retry_with_backoff(attempts: u32, base_ms: u64, mut op: impl FnMut(u32) -> Result<(), String>) -> Result<(), String>：最多尝试 attempts 次，第 n 次失败后等待 base_ms * 2^(n-1) 毫秒再试，成功立即返回 Ok，全失败返回最后一次的 Err。② 在 src/client.rs 实现 pub fn fetch_with_retry(url: &str) -> Result<String, String>，内部用 retry_with_backoff，url 以 \"http\" 开头才请求，否则返回 Err。③ 补单元测试覆盖：第一次就成功、全失败、中途成功。cargo test 全绿。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条全绿，且 grep -q 'fn retry_with_backoff' src/backoff.rs 且 grep -q 'retry_with_backoff' src/client.rs",
)

TASKS["t11"] = dict(
    name="money",
    files={
        "src/lib.rs": """
            //! Money formatting.

            pub mod euro;
            pub mod usd;

            pub use euro::format_cents;
        """,
        "src/euro.rs": """
            //! Euro formatting.

            /// Format cents as a euro string.
            pub fn format_cents(cents: i64) -> String {
                format!("{} EUR", cents)
            }
        """,
        "src/usd.rs": """
            //! US dollar formatting.

            /// Format cents as a dollar string.
            pub fn format_cents(cents: i64) -> String {
                format!("{} USD", cents)
            }
        """,
    },
    task="这个 crate 里有两份几乎一样的金额格式化实现（src/euro.rs 和 src/usd.rs 各一份 format_cents）。统一成一个共享实现：新建 src/format.rs 放 pub fn format_cents(cents: i64, unit: &str) -> String，两边改成调用它，公开路径保持不变（crate::format_cents 仍可用），删除重复代码。cargo test 全绿。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条全绿，且 test -f src/format.rs，且两边只做转调（grep -q 'format::format_cents' src/euro.rs 与 src/usd.rs）——不要求函数名只剩一处：公开路径要求两处都留",
)

TASKS["t12"] = dict(
    name="pairs",
    files={"src/lib.rs": """
        //! Pair enumeration.

        /// All index pairs (i, j) with i < j.
        pub fn pair_indices(len: usize) -> Vec<(usize, usize)> {
            let mut out = Vec::new();
            for i in 0..len {
                for j in (i + 1)..len {
                    out.push((i, j));
                }
            }
            out
        }
    """},
    task="pair_indices 现在是 O(n²) 的双重循环，len 很大时很慢。改成单次遍历的 O(n) 实现（结果顺序必须与原来完全一致：按 i 升序、同 i 内按 j 升序），并补一个测试用 len=10000 的输入断言结果条数与顺序。cargo test 全绿。",
    accept="cargo test 2>&1 | grep 'test result' 的第一条全绿，且 grep -q '10000' src/lib.rs",
)


def write_tasks_md() -> None:
    """The task pack: one section per task — the text to paste verbatim plus
    the objective acceptance. Generated from the SAME spec as the fixtures, so
    the two can never drift."""
    lines = [
        "# human-pk 全量 · 12 题（投喂时一字不差）",
        "",
        "每题一个净场 crate：`notes/tools-improve/human-pk-full/fixtures/tNN/`（复制到 /tmp 用）。",
        "验收命令都在**净场目录**里跑；`grep 'test result'` 看**第一条**（单元测试段），最后一条是 doc-tests。",
        "",
    ]
    for task_id, spec in TASKS.items():
        lines += [
            f"## {task_id.upper()}（{spec['name']}）",
            "",
            "```",
            spec["task"].strip(),
            "```",
            "",
            f"验收：{spec['accept']}",
            "",
        ]
    (ROOT.parent / "tasks.md").write_text("\n".join(lines))


def write_order_md() -> None:
    """The 24-run order: one arm per task per slot, same-task arms far apart
    (anti-learning), arms interleaved so no arm owns the fresh hours."""
    import random

    pairs = [(t, a) for t in sorted(TASKS) for a in ("P1", "P3")]
    rng = random.Random(20261205)
    rng.shuffle(pairs)
    # Push same-task arms apart: swap offenders with the farthest slot.
    for _ in range(400):
        moved = False
        for i, (t, _) in enumerate(pairs):
            j = next((k for k, (t2, _) in enumerate(pairs) if t2 == t and k != i), None)
            if j is None:
                continue
            if abs(i - j) < 6:
                far = max(range(len(pairs)), key=lambda k: min(abs(k - i), abs(k - j)))
                if far not in (i, j):
                    pairs[far], pairs[j] = pairs[j], pairs[far]
                    moved = True
        if not moved:
            break
    lines = [
        "# 24 局顺序（2026-12-05 抽签，seed=20261205）",
        "",
        "同题两臂至少隔 6 局（防你记答案），两臂交错（不让某一臂独占清醒时段）。",
        "",
        "| 局 | 题 | 臂 | 谁跑 |",
        "|---|---|---|---|",
    ]
    for idx, (task_id, arm) in enumerate(pairs, start=1):
        lines.append(f"| {idx} | {task_id.upper()} | {arm} | {'你' if arm == 'P1' else '我（无头）'} |")
    lines += ["", "抽签不透明：如果你中途想换顺序，随意，但记在 runs.csv 的 notes 里。"]
    (ROOT.parent / "ORDER.md").write_text("\n".join(lines) + "\n")


def write_tasks_json() -> None:
    """The task texts as JSON — the headless arm feeds these verbatim, so the
    wording can never drift from the fixtures' spec."""
    import json

    payload = {task_id: spec["task"].strip() for task_id, spec in TASKS.items()}
    (ROOT.parent / "tasks.json").write_text(
        json.dumps(payload, ensure_ascii=False, indent=2) + "\n"
    )


def main() -> None:
    for task_id, spec in TASKS.items():
        base = ROOT / task_id
        (base / "src").mkdir(parents=True, exist_ok=True)
        (base / "Cargo.toml").write_text(CARGO.format(name=spec["name"]))
        for rel, body in spec["files"].items():
            path = base / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(textwrap.dedent(body).lstrip("\n"))
        print(f"{task_id}: {spec['name']}")
    write_tasks_md()
    write_tasks_json()
    write_order_md()
    print("wrote tasks.md + ORDER.md")


if __name__ == "__main__":
    main()
