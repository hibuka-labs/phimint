#!/usr/bin/env bash
# Gates entry point — runs the three knives of the regression ratchet.
# Design: notes/competitor-improve/A-arch-quality.md §3.1.
#
#   test-count.sh  judge-count ratchet (count never down, baseline never down)
#   canary.sh      proof of life for the compile gate itself
#   layers.sh      family dependency direction (no reverse edges)
#
# Wired into CI on the linux job only (gates are bash); the windows job skips
# them on purpose — platform checks are a separate gate, and gates must not
# become a new false-red source there. Local macOS runs this directly.
#
# All three knives run even if an earlier one goes red, so one run reports the
# full picture; the exit code is red if any knife is red.

set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

declare -a names=()
declare -a verdicts=()
overall=0

run_knife() {
  local name="$1" script="$2" status
  echo "── ${name} ─────────────────────────────"
  bash "$script"
  status=$?
  if [ "$status" -eq 0 ]; then
    names+=("$name")
    verdicts+=("✅")
  else
    names+=("$name")
    verdicts+=("❌")
    overall=1
  fi
  echo
}

run_knife "test-count" "gates/test-count.sh"
run_knife "canary"     "gates/canary.sh"
run_knife "layers"     "gates/layers.sh"

echo "── gates 汇总 ─────────────────────────"
i=0
while [ "$i" -lt "${#names[@]}" ]; do
  echo "  ${verdicts[$i]} ${names[$i]}"
  i=$((i + 1))
done

if [ "$overall" -ne 0 ]; then
  echo "gates: RED"
else
  echo "gates: GREEN"
fi
exit "$overall"
