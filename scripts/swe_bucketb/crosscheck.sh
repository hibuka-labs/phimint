#!/usr/bin/env bash
# Cross-check one instance with the env builder's OWN test entry
# (~/swe-envs/<iid>/run_test.sh), independent of the official swebench parser.
#
#   crosscheck.sh <instance_id>
#
# Prints the per-test lines the local entry reports for the FAIL_TO_PASS
# names, so a FAIL verdict can be confirmed (or busted) without the official
# parser in the loop.
set -uo pipefail

PKDIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# python with pyarrow/datasets — the claw venv on this machine
PY="${PK_PYTHON:-$HOME/venvs/claw/bin/python}"

iid="$1"
ENV_DIR="$HOME/swe-envs/$iid"
REPO="$ENV_DIR/repo"
LOGS="$HOME/swe-envs/_logs"

base=$("$PY" -c "import json;print(json.load(open('$HOME/swe-envs/MANIFEST.json'))['$iid']['base_commit'])")

if [ -f "$ENV_DIR/test_patch.diff" ]; then
  TPATCH="$ENV_DIR/test_patch.diff"
else
  TPATCH="$ENV_DIR/official-test.patch"
fi
TFILES_LIST=$(git -C "$REPO" apply --numstat "$TPATCH" 2>/dev/null | awk '{print $NF}')

git -C "$REPO" checkout -f "$base" -- . >/dev/null 2>&1
git -C "$REPO" reset --hard "$base" >/dev/null 2>&1
git -C "$REPO" clean -fd >/dev/null 2>&1

if [ -s "$LOGS/$iid.patch" ]; then
  git -C "$REPO" apply --whitespace=nowarn "$LOGS/$iid.patch" >/dev/null 2>&1 || echo "patch failed"
fi
for f in $TFILES_LIST; do
  [ -n "$f" ] && git -C "$REPO" checkout "$base" -- "$f" 2>/dev/null
done

( cd "$REPO" && "$ENV_DIR/run_test.sh" ) > "$LOGS/$iid.localtest.log" 2>&1

for f in $TFILES_LIST; do
  [ -n "$f" ] && git -C "$REPO" checkout "$base" -- "$f" 2>/dev/null
done

git -C "$REPO" checkout -f "$base" -- . >/dev/null 2>&1
git -C "$REPO" reset --hard "$base" >/dev/null 2>&1
git -C "$REPO" clean -fd >/dev/null 2>&1

echo "=== $iid : FAIL_TO_PASS lines in the env's own entry ==="
"$PY" - "$iid" "$LOGS/$iid.localtest.log" <<'EOF'
import json, os, re, sys
iid, log = sys.argv[1], sys.argv[2]
man = json.load(open(os.path.expanduser("~/swe-envs/MANIFEST.json")))
text = open(log, errors="replace").read()
lines = text.split("\n")
for t in man[iid]["FAIL_TO_PASS"]:
    # match on the trailing part of the test id (the human-readable name)
    tail = t.split("::")[-1].split(".")[-1].split("#")[-1].split("(")[0].strip()
    hits = [l for l in lines if tail and tail in l]
    verdict = "NO-LINE"
    for h in hits:
        low = h.lower()
        if re.search(r"\bfail|error|✕|not ok|\bFAILED\b", h, re.I):
            verdict = "FAIL"
            break
        if re.search(r"\bpass|ok\b|✓|✓|PASSED|\bOK\b", h, re.I):
            verdict = "PASS"
    print(f"  {t[:70]:70s} -> {verdict}   ({len(hits)} line(s))")
print(f"  exit-summary: {[l for l in lines if 'passed' in l.lower() or 'failed' in l.lower()][-3:]}")
EOF
