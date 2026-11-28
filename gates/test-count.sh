#!/usr/bin/env bash
# Gates knife 1 — test-count ratchet.
# Design: notes/competitor-improve/A-arch-quality.md §3.1 (knife 1).
#
# Counts test functions by SOURCE REGEX: attribute lines `#[test]` /
# `#[tokio::test(...)]` in src/ + tests/. NOT `cargo test -- --list` — after
# the feature gates landed, the default build compiles almost no tests (known
# trap), so the gate's caliber is the plain source count + plain `cargo test`.
# Assertion lines are deliberately not counted (comment churn would false-hit).
#
# Ratchet rules:
#   current <  baseline        -> RED   (tests were deleted)
#   current >  baseline        -> WARN  (bump the baseline IN THIS COMMIT)
#   baseline <  historical max -> RED   (baseline lowered; the ratchet only turns up)
#
# Audit seam: a baseline change must land IN A COMMIT. The historical max is
# computed from git history, so a lowered baseline stays red even after it is
# committed.
#
# Known blind spot (accepted by design): a test "deleted" by wrapping it in a
# /* */ block comment still matches the line regex. The realistic threat —
# a rewrite that drops whole test fns — is caught.

set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BASELINE_FILE="gates/test-count.baseline"
ATTR_RE='^[[:space:]]*#\[(tokio::)?test(\(|\])'

count_tests() {
  # grep exits 1 on zero matches; keep the pipeline alive under `pipefail`.
  { grep -rEn --include='*.rs' "$ATTR_RE" src tests || true; } | wc -l | tr -d '[:space:]'
}

if [ ! -f "$BASELINE_FILE" ]; then
  echo "❌ test-count: missing $BASELINE_FILE"
  exit 2
fi

current="$(count_tests)"
baseline="$(head -1 "$BASELINE_FILE" | tr -cd '0-9')"
if [ -z "$baseline" ]; then
  echo "❌ test-count: $BASELINE_FILE has no numeric baseline"
  exit 2
fi

verdict=0

# -- historical max of the baseline file (ratchet: never down) --------------
max_seen=""
max_commit=""
if git rev-parse --verify HEAD >/dev/null 2>&1; then
  while read -r commit; do
    [ -z "$commit" ] && continue
    v="$(git show "${commit}:${BASELINE_FILE}" 2>/dev/null | head -1 | grep -oE '[0-9]+' | head -1 || true)"
    [ -z "$v" ] && continue
    if [ -z "$max_seen" ] || [ "$v" -gt "$max_seen" ]; then
      max_seen="$v"
      max_commit="$commit"
    fi
  done <<EOF
$(git rev-list HEAD -- "$BASELINE_FILE" 2>/dev/null || true)
EOF
fi

if [ -n "$max_seen" ] && [ "$baseline" -lt "$max_seen" ]; then
  echo "❌ test-count: baseline 下调 —— 当前 ${baseline} < 历史最高 ${max_seen}（${max_commit}）。棘轮只升不降。"
  verdict=1
fi

# -- current count vs baseline ---------------------------------------------
if [ "$current" -lt "$baseline" ]; then
  echo "❌ test-count: 判据跌破基线 —— current=${current} baseline=${baseline} 差值=$((current - baseline))（测试被删）。"
  verdict=1
elif [ "$current" -gt "$baseline" ]; then
  echo "⚠️  test-count: 判据新增 $((current - baseline)) 条 —— 请把 gates/test-count.baseline bump 到 ${current} 并进本提交（baseline 变更必须落在提交里：棘轮审计缝）。"
fi

if [ "$verdict" -eq 0 ]; then
  last_change="(尚未入 git)"
  if git rev-parse --verify HEAD >/dev/null 2>&1; then
    last_change="$(git log -1 --format='%h %s' -- "$BASELINE_FILE" 2>/dev/null || true)"
  [ -z "$last_change" ] && last_change="(尚未入 git：首提交后启用下调保护)"
  fi
  echo "✅ test-count: current=${current} baseline=${baseline}（baseline 最近变更：${last_change}）"
fi

exit "$verdict"
