#!/usr/bin/env bash
# Prepare a clean run workspace for one human-pk task and launch the arm.
#
#   scripts/pk_run.sh t02 P1        # phimint arm, fresh copy of fixtures/t02
#   scripts/pk_run.sh t02 P1 --cc   # Claude Code arm (headless is ours)
#
# The copy is ALWAYS a fresh directory (a stale workspace is how a task ends
# up graded against another task's code -- P0 lesson: T02 ran in T10's dir and
# the agent rightly asked "there is no `mode` here"; the run was void).
set -euo pipefail

task="${1:?usage: pk_run.sh <taskNN> <P1|P3> [--cc]}"
arm="${2:?usage: pk_run.sh <taskNN> <P1|P3> [--cc]}"
mode="${3:-}"

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
fixture="$repo_root/notes/tools-improve/human-pk-full/fixtures/$task"
[ -d "$fixture" ] || { echo "no fixture: $fixture" >&2; exit 1; }

work="/tmp/pk-${task}-${arm}"
if [ -e "$work" ]; then
  echo "workspace exists: $work" >&2
  echo "rename it away (it holds a previous run's code) and re-run:" >&2
  echo "  mv $work ${work}.stale-\$(date +%s)" >&2
  exit 1
fi
cp -r "$fixture" "$work"
git -C "$work" init -q .
# Baseline commit: after this, `git diff --stat` is exactly what the agent
# changed — the drift metric (files touched outside the task's scope).
git -C "$work" add -A && git -C "$work" -c user.email=pk@local -c user.name=pk commit -q -m baseline
echo "workspace: $work  (task text: notes/tools-improve/human-pk-full/tasks.md)"
cd "$work"

if [ "$mode" = "--cc" ]; then
  echo "arm: Claude Code (headless is driven by the harness, not by hand)"
  exec claude
fi
exec phimint
