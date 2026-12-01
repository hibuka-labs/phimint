#!/usr/bin/env bash
# evals entry point: build the ruler + the binary under test, run the batch,
# write evals/out/<date>.json (three rates + per-task rows).
#
#   bash evals/run.sh                    # all 10 tasks
#   bash evals/run.sh --tasks t01,t04    # a subset (id or prefix)
#   PHIMINT_BIN=target/release/phimint bash evals/run.sh
#
# Live model required (the measured object is the product+model stack):
# config defaults to ~/.phimint/config.json, override with PHIMINT_EVAL_CONFIG.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BIN="${PHIMINT_BIN:-target/debug/phimint}"
if [ ! -x "$BIN" ]; then
  echo "building phimint -> $BIN"
  cargo build -q --bin phimint
fi
cargo build -q --example eval_score

python3 evals/runner.py \
  --binary "$BIN" \
  --score-bin target/debug/examples/eval_score \
  "$@"
