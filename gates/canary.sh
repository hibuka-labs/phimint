#!/usr/bin/env bash
# Gates knife 2 — canary self-check.
# Design: notes/competitor-improve/A-arch-quality.md §3.1 (knife 2).
#
# The gate itself can be dead: green because nothing is actually checking.
# Proof of life: inject a file that MUST NOT compile, run the real compile
# check, and assert (1) it exits non-zero AND (2) the diagnostic points at the
# canary file — a red caused by some unrelated error is NOT proof of life.
#
# Placement note (calibrated 2026-11-28): the canary lives in tests/, not
# src/ as the design draft wrote. A stray .rs under src/ is not in the module
# tree and is never compiled, so a src/ canary would be invisible to
# `cargo check` and this knife would report "gate dead" forever. Every
# tests/*.rs IS auto-discovered as its own crate, and `cargo check
# --all-targets` must compile it. Same acceptance behavior as the draft.
#
# Runs only in CI or on explicit invocation (gates/run.sh) — a deliberate
# compile failure must never surprise a plain `cargo test`.
#
# Negative run (acceptance §4): comment out the CHECK line below and this
# script must report 「门禁哑了」 on its own — that is the self-report working.

set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

CANARY="tests/__gate_canary_$$.rs"
trap 'rm -f "$CANARY"' EXIT

cat > "$CANARY" <<'EOF'
// Gate canary — injected by gates/canary.sh, deleted on exit.
// This file must NEVER compile: the body type does not match the signature.
fn __gate_canary_must_not_compile() -> i32 {
    "this is not an i32"
}
EOF

status=0
out=""
# CHECK (comment this line out to run the negative test — the script must
# then self-report 「门禁哑了」):
out="$(cargo check --all-targets 2>&1)" || status=$?

if [ "$status" -eq 0 ]; then
  echo "❌ 门禁哑了：注入必然编译不过的 ${CANARY} 后 cargo check 仍然通过 —— 编译门禁没有在检查。"
  exit 1
fi

if ! printf '%s\n' "$out" | grep -qF "$(basename "$CANARY")"; then
  echo "❌ 门禁哑了/假红：cargo check 判红但诊断未指向 $(basename "$CANARY")（红在别处，不能当作门禁活着的证据）。尾部诊断："
  printf '%s\n' "$out" | tail -5
  exit 1
fi

echo "✅ canary: 编译门禁活着（注入 $(basename "$CANARY") 后判红，诊断指向 canary 文件）"
