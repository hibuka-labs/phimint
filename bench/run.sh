#!/usr/bin/env bash
# bench/run.sh — one-shot benchmark baseline for phimint (H-b).
# Design: notes/competitor-improve/H-readme-landing.md §3.2.
#
#   bash bench/run.sh                     # full suite (a/b/c/e + d placeholder)
#   BENCH_IDLE_SECONDS=30 bash bench/run.sh   # quicker smoke run
#
# Env:
#   PHIMINT_BIN=<path>          binary to measure (default: target/release/phimint)
#   BENCH_BUILD=1               force `cargo build --release` first
#   BENCH_COLD_N=10             cold-start repetitions (median of N)
#   BENCH_MEM_TRIALS=3          memory trials (median across trials)
#   BENCH_MEM_SESSIONS=3        concurrent sessions per memory trial
#   BENCH_IDLE_SECONDS=300      idle sampling window
#   BENCH_IDLE_SAMPLE_S=10      idle sampling period
#   BENCH_COMPARE_BIN=<path>    INTERNAL ONLY — run the same suite against a
#                               second binary; output lands in bench/out/internal/.
#                               The internal ledger is generated, never committed,
#                               and README never names a competitor (caliber:
#                               bench/README.md).
#
# Output: bench/out/<UTC stamp>.{md,json} + bench/out/latest.{md,json}, each
# carrying the reproducibility footnote (host CPU/RAM/OS, date, N, binary sha).
# Extra args after `--` are passed straight to bench/measure.py.
#
# Metrics (details + caliber in bench/README.md):
#   a  cold start to first frame   b  RSS: first session + per additional session
#   c  binary size (+ gzip)        e  idle overhead (CPU/RSS while idle)
#   d  same-task token account     — reserved interface, pending the A-arch evals

set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! command -v python3 >/dev/null 2>&1; then
  echo "bench: python3 is required (stdlib only, nothing to install)" >&2
  exit 2
fi

BIN="${PHIMINT_BIN:-target/release/phimint}"
if [ "${BENCH_BUILD:-0}" = "1" ] || [ ! -x "$BIN" ]; then
  echo "bench: building release binary (cargo build --release) …"
  cargo build --release
  BIN="target/release/phimint"
fi
BIN="$(cd "$(dirname "$BIN")" && pwd)/$(basename "$BIN")"

# allow `bench/run.sh -- --cold-n 2 …`: drop the cosmetic separator so the
# extra args reach measure.py's flags
if [ "${1:-}" = "--" ]; then
  shift
fi

measure() {
  local out="$1" label="$2" bin="$3"
  shift 3
  python3 bench/measure.py \
    --bin "$bin" \
    --out "$out" \
    --label "$label" \
    --cold-n "${BENCH_COLD_N:-10}" \
    --mem-trials "${BENCH_MEM_TRIALS:-3}" \
    --mem-sessions "${BENCH_MEM_SESSIONS:-3}" \
    --idle-seconds "${BENCH_IDLE_SECONDS:-300}" \
    --idle-sample-seconds "${BENCH_IDLE_SAMPLE_S:-10}" \
    "$@"
}

echo "bench: target = $BIN"
measure bench/out "$(date -u +%Y%m%d-%H%M%S)" "$BIN" "$@"

# Internal comparison slot (reserved by the caliber decision: comparison data
# is an internal ledger, README publishes phimint's absolute numbers only).
if [ -n "${BENCH_COMPARE_BIN:-}" ]; then
  CMP="$(cd "$(dirname "$BENCH_COMPARE_BIN")" && pwd)/$(basename "$BENCH_COMPARE_BIN")"
  echo
  echo "bench: INTERNAL comparison run against $CMP (never published in README)"
  measure bench/out/internal "compare-$(basename "$CMP")-$(date -u +%Y%m%d-%H%M%S)" "$CMP" "$@"
fi

echo
echo "bench: done — reports in bench/out/ (see bench/README.md for the caliber)"
