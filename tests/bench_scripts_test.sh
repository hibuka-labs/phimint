#!/usr/bin/env bash
# The bench scripts' contract — the tools a maintainer actually runs.
#
#   bash tests/bench_scripts_test.sh
#
# bench/*.sh + measure.py are shell/python tooling the Rust gates never see
# (same argument as tests/install_script_test.sh): a broken one only shows up
# when someone runs the bench on real hardware and gets nothing. Pins:
#
#   1. both shell scripts parse and measure.py compiles;
#   2. run.sh forwards extra args and strips the cosmetic `--` separator —
#      regression pin: argparse read "-- --cold-n 2" as positionals and
#      refused the run ("unrecognized arguments");
#   3. every env knob the runner reads is documented in its header (the
#      header is the CLI reference);
#   4. measure.py's host probes run — regression pin: a stray tuple-comma
#      turned a subprocess result into a tuple and the footnote crashed;
#   5. coverage.sh stays report-only: no --fail-under (banned by
#      A-arch-quality.md §3.3 — coverage reports, it never gates) and it
#      emits a shields endpoint payload.

set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

fail=0
pass() { echo "✅ $1"; }
bad()  { echo "❌ $1"; fail=1; }

# 1 — syntax --------------------------------------------------------------
if bash -n bench/run.sh && bash -n bench/coverage.sh; then
  pass "shell scripts parse (bash -n)"
else
  bad "shell scripts parse (bash -n)"
fi
if python3 -c "import ast; ast.parse(open('bench/measure.py').read())"; then
  pass "measure.py compiles"
else
  bad "measure.py compiles"
fi

# 2 — run.sh arg forwarding, with and without the `--` separator ----------
# PHIMINT_BIN=/bin/true skips the build; --help short-circuits before any
# measurement, so this exercises the whole runner plumbing in milliseconds.
for form in "-- --help" "--help"; do
  if out="$(PHIMINT_BIN=/bin/true bash bench/run.sh $form 2>&1)" \
     && grep -q "usage: measure.py" <<<"$out"; then
    pass "run.sh $form reaches measure.py"
  else
    bad "run.sh $form reaches measure.py"
  fi
done

# 3 — header documents every env knob the runner reads --------------------
header="$(awk '/^set -euo/{exit} {print}' bench/run.sh)"
missing=""
for v in $(grep -oE '(BENCH|PHIMINT)_[A-Z_]+' bench/run.sh | sort -u); do
  grep -q "$v" <<<"$header" || missing="$missing $v"
done
if [ -z "$missing" ]; then
  pass "run.sh header documents every env knob"
else
  bad "run.sh header undocumented:$missing"
fi

# 4 — measure.py host probes actually run ---------------------------------
if python3 - <<'PYEOF'
import importlib.util
spec = importlib.util.spec_from_file_location("bench_measure", "bench/measure.py")
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)
assert m.git_rev(), "git_rev() returned empty"
assert m.host_info()["cpu"], "host_info() has no cpu"
assert m._parse_cputime("1:02:03.5") == 3723.5
assert m._has_paint(b"\x1b[1;1H\x1b[1m\xe2\x96\x88") and not m._has_paint(b"\x1b[2J\x1b[1;1H")
PYEOF
then
  pass "measure.py host probes run (git_rev/host_info/cputime/paint)"
else
  bad "measure.py host probes run (git_rev/host_info/cputime/paint)"
fi

# 5 — coverage.sh stays report-only --------------------------------------
# (comment lines excluded: the header explains the ban and names the flag)
active_code="$(grep -vE '^[[:space:]]*#' bench/coverage.sh)"
if grep -q -- "--fail-under" <<<"$active_code"; then
  bad "coverage.sh has no coverage floor (--fail-under is banned: 只报不棘轮)"
else
  pass "coverage.sh has no coverage floor (只报不棘轮)"
fi
if grep -q '"schemaVersion"' bench/coverage.sh && grep -q 'shields' bench/coverage.sh; then
  pass "coverage.sh emits a shields endpoint payload"
else
  bad "coverage.sh emits a shields endpoint payload"
fi

if [ "$fail" -ne 0 ]; then
  echo "bench_scripts_test: RED"
  exit 1
fi
echo "bench_scripts_test: GREEN"
