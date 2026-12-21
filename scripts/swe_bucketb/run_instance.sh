#!/usr/bin/env bash
# Phase A: one phimint run per instance.
#
#   run_instance.sh <instance_id>
#
# - reset the repo to the base commit first (the env must start pristine)
# - run phimint headless with the instance's toolchain on PATH
# - capture the agent patch the way SWE-bench does (git add -A + diff vs base)
# - reset the repo again so the next instance starts clean
#
# Judging happens in phase B, off the captured patch.
set -uo pipefail

PKDIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# python with pyarrow/datasets — the claw venv on this machine
PY="${PK_PYTHON:-$HOME/venvs/claw/bin/python}"

iid="$1"
LOGS="$HOME/swe-envs/_logs"
PHIMINT="/Users/kangzengchen/source/buka/buka-works/phimint/target/release/phimint"
MODEL="alit-deepseek-v4.1-flash-1214"
TIMEOUT=1800
MAX_TURNS=300

# shellcheck source=$PKDIR/env.sh
source "$PKDIR/env.sh"

ENV_DIR="$HOME/swe-envs/$iid"
REPO="$ENV_DIR/repo"
mkdir -p "$LOGS"

base=$("$PY" -c "import json;print(json.load(open('$HOME/swe-envs/MANIFEST.json'))['$iid']['base_commit'])")

reset_repo() {
  git -C "$REPO" checkout -f "$base" -- . 2>/dev/null
  git -C "$REPO" reset --hard "$base" >/dev/null 2>&1
  git -C "$REPO" clean -fd >/dev/null 2>&1
}

reset_repo
start=$(date +%s)

cd "$REPO" || exit 1
pk_env "$iid"

"$PHIMINT" --headless \
  --profile face-lite \
  --prompt-file "$ENV_DIR/task.md" \
  --output-json "$LOGS/$iid.json" \
  --timeout "$TIMEOUT" \
  --max-turns "$MAX_TURNS" \
  --autonomous \
  --model "$MODEL" --lite-model "$MODEL" --advanced-model "$MODEL" \
  --approval auto \
  --no-update-check \
  --screen-probe off \
  > "$LOGS/$iid.stdout.log" 2>&1
rc=$?
end=$(date +%s)
wall=$(( end - start ))

# capture the patch the way the SWE-bench harness does
git -C "$REPO" add -A >/dev/null 2>&1
git -C "$REPO" diff --cached "$base" > "$LOGS/$iid.patch" 2>/dev/null
patch_bytes=$(wc -c < "$LOGS/$iid.patch" | tr -d ' ')
files=$(git -C "$REPO" diff --cached --name-only "$base" 2>/dev/null | wc -l | tr -d ' ')
git -C "$REPO" reset >/dev/null 2>&1

reset_repo

sid=$("$PY" -c "
import json,sys
try:
    d=json.load(open('$LOGS/$iid.json'))
    print(d.get('session_dir','').rsplit('/',1)[-1])
except Exception:
    print('')
")

printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$iid" "$rc" "$wall" "$patch_bytes" "$files" "$sid" >> "$LOGS/_phaseA.tsv"
echo "[$iid] rc=$rc wall=${wall}s patch=${patch_bytes}B files=$files sid=$sid"
