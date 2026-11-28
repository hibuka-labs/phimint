#!/usr/bin/env bash
# Gates knife 3 — family dependency-direction check.
# Design: notes/competitor-improve/A-arch-quality.md §3.1 (knife 3).
#
# Layer table (product shell at the top; dependencies may only point at the
# same layer or deeper). A REVERSE edge — a deeper (inner) crate depending on
# a shallower (outer) one — is red. Same-layer edges are horizontal, allowed.
#
#   L0 phimint (product shell)
#   L1 phi-agent-tui / phi-agent
#   L2 agent-works / phi-kernel-tools / code-intel / phi-tools / phi-canvas / phi-tui
#   L3 agent-base / agent-types / phi-telemetry
#   L4 llm-unified / llm-trait (the llm-providers crates) / codexec / log-core
#      / phi-ns / phi-ns-browser / phi-ns-desktop / phi-ns-mobile / phi-wire-*
#      / phi-cap
#
# Calibration against the real tree (design: "以实际 cargo tree 校准"):
#   - phi-telemetry sits at L3, not L4: it depends on agent-base (normal), so
#     L4 would make the live graph itself reverse. L3 is the minimal move that
#     legalizes the existing edge (its dependents are L0/L1 only).
#   - agent-types = the agent-base sub-crate -> L3.
#   - phi-wire-client/adapter/protocol (the phi-ns orbit's wire crates) -> L4.
#   - design's "llm-providers" = llm-unified + llm-trait (the two crates of
#     the llm-providers repo) -> L4.
#
# Edge source: `cargo metadata` DECLARED dependency edges, kinds normal+dev.
# The draft said `cargo tree -e normal,dev`, but cargo tree's resolve graph
# does not contain dev-dependencies of non-workspace crates at all (probe:
# `cargo tree -i codexec -e dev` is empty although agent-works dev-depends on
# codexec) — so "dev 边必须查" is uncheckable there. `cargo metadata` lists
# every declared edge with its kind, which is exactly the layering smell the
# dev-edge requirement targets (a dev edge activates the day someone runs
# tests). Resolution is registry in CI and path-patched locally; the declared
# edge shape is identical either way. Build-dep edges are not checked
# (design: normal,dev).
#
# Scope: the phimint-repo view only (family-repo gates come later).

set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

layer_of() {
  case "$1" in
    phimint) echo 0 ;;
    phi-agent-tui|phi-agent) echo 1 ;;
    agent-works|phi-kernel-tools|code-intel|phi-tools|phi-canvas|phi-tui) echo 2 ;;
    agent-base|agent-types|phi-telemetry) echo 3 ;;
    llm-unified|llm-trait|codexec|log-core|phi-ns|phi-ns-browser|phi-ns-desktop|phi-ns-mobile|phi-wire-*|phi-cap) echo 4 ;;
    *) echo "" ;;
  esac
}

# Declared edges among family-ish crates, kinds aggregated per pair.
EDGES="$(cargo metadata --format-version 1 2>/dev/null | python3 -c '
import json, sys

def familyish(n):
    return (n.startswith(("phi-", "agent-", "llm-"))
            or n in ("phimint", "codexec", "code-intel", "log-core"))

meta = json.load(sys.stdin)
pairs = {}
for p in meta["packages"]:
    a = p["name"]
    if not familyish(a):
        continue
    for d in p["dependencies"]:
        b = d["name"]
        if b == a or not familyish(b):
            continue
        kind = d["kind"] or "normal"
        if kind not in ("normal", "dev"):
            continue
        pairs.setdefault((a, b), set()).add(kind)
for (a, b), kinds in sorted(pairs.items()):
    print(a + "\t" + b + "\t" + ",".join(sorted(kinds)))
')"

if [ -z "$EDGES" ]; then
  echo "❌ layers: cargo metadata returned no family edges — the resolver (or the extractor) is broken; treating as red."
  exit 1
fi

verdict=0
edge_count=0
warned=""
while IFS=$'\t' read -r a b kinds; do
  [ -z "$a" ] && continue
  edge_count=$((edge_count + 1))
  la="$(layer_of "$a")"
  lb="$(layer_of "$b")"
  if [ -z "$la" ] || [ -z "$lb" ]; then
    warned="${warned}    ⚠️  未分层的家族名：${a}→${b} [${kinds}]（补进 gates/layers.sh 的层表）\n"
    continue
  fi
  if [ "$lb" -lt "$la" ]; then
    echo "❌ layers: 反向依赖边 —— ${a}(L${la}) → ${b}(L${lb}) [${kinds}]：深层不得依赖浅层。"
    verdict=1
  fi
done <<EOF
$EDGES
EOF

if [ -n "$warned" ]; then
  printf '%b' "$warned"
fi

if [ "$verdict" -eq 0 ]; then
  echo "✅ layers: ${edge_count} 条家族边（normal+dev）无反向。"
fi
exit "$verdict"
