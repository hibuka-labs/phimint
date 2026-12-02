#!/usr/bin/env bash
# bench/coverage.sh — one-shot test coverage via cargo-llvm-cov.
# Design: notes/competitor-improve/A-arch-quality.md §3.3.
#
#   bash bench/coverage.sh
#
# Caliber (documented so the badge number means one thing):
#   line coverage over the RUST-ONLY part of the crate, measured by PLAIN
#   `cargo test` (default features — the same caliber as the gates; no
#   feature-gate compilation, see gates/test-count.sh for why the plain build
#   is the gate's caliber).
#
#   RUST-ONLY is the deliberate scope: cargo-llvm-cov instruments the Rust
#   crate, so the Python surfaces (scripts/, bench/, gates/) are NOT in the
#   denominator. Those surfaces have their own gates (gates/run.sh runs the
#   bash contract tests), so the number here means "how much of the Rust
#   product is exercised", not "how much of the repo".
#
# Coverage REPORTS, it never gates: no --fail-under, no ratchet. A coverage
# floor produces padding tests (A-arch §3.3 取舍). The job in CI is green as
# long as the tooling runs; the number itself is data for the README badge.
#
# Badge source: bench/out/coverage/shields.json is a shields.io endpoint
# payload (self-reported). The badge message is exactly the number this script
# prints. The same measurement is also uploaded to codecov (see the coverage
# job in .github/workflows/ci.yml) — the two share this script and therefore
# this caliber; the shields payload stays the badge because it does not need
# a third-party service to be reachable.
#
# Output (overwritten each run):
#   bench/out/coverage/summary.txt     human table (per-file + TOTAL)
#   bench/out/coverage/llvm-cov.json   raw llvm-cov export (per-file data)
#   bench/out/coverage/coverage.json   machine summary + lowest-coverage files
#   bench/out/coverage/shields.json    shields endpoint payload
#
# Requires cargo-llvm-cov + the llvm-tools component. Not auto-installed:
#   cargo install cargo-llvm-cov
#   rustup component add llvm-tools-preview

set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! cargo llvm-cov --version >/dev/null 2>&1; then
  echo "coverage: cargo-llvm-cov not found." >&2
  echo "  install: cargo install cargo-llvm-cov && rustup component add llvm-tools-preview" >&2
  exit 2
fi

OUT="bench/out/coverage"
mkdir -p "$OUT"

echo "coverage: running instrumented tests (plain cargo test caliber) …"
cargo llvm-cov --no-report

echo "coverage: reporting …"
cargo llvm-cov report | tee "$OUT/summary.txt"
cargo llvm-cov report --json --output-path "$OUT/llvm-cov.json"

python3 - "$OUT" <<'PYEOF'
import json, sys

out = sys.argv[1]
with open(f"{out}/llvm-cov.json") as f:
    export = json.load(f)

totals = export["data"][0]["totals"]
lines = totals["lines"]
percent = lines["percent"] if "percent" in lines else round(
    100.0 * lines["covered"] / lines["count"], 2)

# Lowest-coverage files = the priority worklist for test reinforcement
# (A-arch §3.3: rank by low coverage × high risk; test code excluded by
# cargo-llvm-cov's default ignore rules).
files = []
for fe in export["data"][0].get("files", []):
    lt = fe["summary"]["lines"]
    p = lt.get("percent", round(100.0 * lt["covered"] / lt["count"], 2) if lt["count"] else 100.0)
    files.append({"path": fe["filename"], "lines_percent": p,
                  "lines_covered": lt["covered"], "lines_total": lt["count"]})
files.sort(key=lambda r: (r["lines_percent"], -r["lines_total"]))

summary = {
    "caliber": "Rust-only line coverage, plain cargo test (default features)",
    "lines_percent": round(percent, 2),
    "lines_covered": lines["covered"],
    "lines_total": lines["count"],
    "functions_percent": totals["functions"].get("percent"),
    "regions_percent": totals["regions"].get("percent"),
    "lowest_coverage_files": files[:20],
}
with open(f"{out}/coverage.json", "w") as f:
    json.dump(summary, f, indent=2)
    f.write("\n")

# shields.io endpoint payload — self-reported badge source. The message is
# exactly the number coverage.json / the summary table show.
pct = summary["lines_percent"]
color = "green" if pct >= 80 else ("yellow" if pct >= 50 else "red")
shields = {"schemaVersion": 1, "label": "coverage",
           "message": f"{pct:.1f}%", "color": color}
with open(f"{out}/shields.json", "w") as f:
    json.dump(shields, f, indent=2)
    f.write("\n")

print(f"coverage: line {pct:.1f}% "
      f"({lines['covered']}/{lines['count']} lines) — "
      f"shields payload in {out}/shields.json")
PYEOF

echo "coverage: done — outputs in $OUT/ (report-only; never a gate)"
