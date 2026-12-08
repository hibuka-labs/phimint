#!/usr/bin/env python3
"""evals batch runner — drives REAL phimint sessions over the PTY harness.

The second consumer of scripts/pty_smoke/harness.py: per its module docstring,
the product-specific parts are exactly two functions — `write_config()` and
`spawn_argv()` — which are replaced here with the real product shape (a real
model config, no mock). Everything else (bare-PTY spawn, DSR auto-answer,
TIOCSWINSZ, HOME isolation, CSI replay) is lifted as-is.

One task = one isolated world: fixture copy → spawn → submit prompt → wait
for the session to go quiet → quit → record. Scoring never happens here; the
`eval_score` example owns it (one scoring path for live runs and offline
tests alike).

Usage (normally via evals/run.sh):
    python3 evals/runner.py --binary target/debug/phimint \
        --score-bin target/debug/examples/eval_score [--tasks t01,t04] \
        [--config ~/.phimint/config.json] [--out evals/out/2026-11-30.json]
"""

import argparse
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import time
import types
from pathlib import Path

EVALS_DIR = Path(__file__).resolve().parent
REPO = EVALS_DIR.parent

# ── lift the harness ─────────────────────────────────────────────────────
_spec = importlib.util.spec_from_file_location(
    "pty_harness", REPO / "scripts" / "pty_smoke" / "harness.py")
harness = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(harness)


def write_config(home, mock_port, tiers=None):
    """Real config, copied verbatim — the A/B arms must see one and the same
    configuration, so nothing is merged or rewritten (tips popups included)."""
    src = Path(os.environ.get("PHIMINT_EVAL_CONFIG", Path.home() / ".phimint" / "config.json"))
    if not src.is_file():
        raise SystemExit(f"evals runner: no model config at {src} "
                         "(set PHIMINT_EVAL_CONFIG)")
    cfg_path = Path(home) / ".phimint" / "config.json"
    cfg_path.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, cfg_path)
    return str(cfg_path)


def spawn_argv(binary, ws, cfg_path, session_id, approval=None, model=None):
    """Real CLI shape: model/base_url/api_key come from the config file.

    The harness always passes `model` (the mock consumer names it explicitly);
    this consumer deliberately ignores it so the config's `model` wins.
    """
    del model
    return [
        binary,
        "--workspace", ws,
        "--config", cfg_path,
        "--no-update-check",
        "--banner", "off",
        "--session", session_id,
        "--approval", approval or "auto",
    ]


harness.write_config = write_config
harness.spawn_argv = spawn_argv


# ── one task ─────────────────────────────────────────────────────────────

def session_activity(session_dir: Path) -> float:
    """Newest mtime in the session tree — the heartbeat that says the agent
    is still working (messages.jsonl only lands at turn boundaries)."""
    newest = 0.0
    if not session_dir.is_dir():
        return newest
    for p in session_dir.rglob("*"):
        try:
            newest = max(newest, p.stat().st_mtime)
        except OSError:
            pass
    return newest


def last_message_is_final(session_dir: Path) -> bool:
    """True when the recording ends on an Assistant turn with no tool calls."""
    path = session_dir / "messages.jsonl"
    if not path.is_file():
        return False
    try:
        lines = [ln for ln in path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        if not lines:
            return False
        entry = json.loads(lines[-1])
        msg = entry.get("Assistant")
        if msg is None:
            return False
        return not msg.get("tool_calls")
    except (OSError, json.JSONDecodeError):
        return False


def wait_done(drv, session_dir: Path, deadline: float, quiet_s: float):
    """Wait until the session records a final assistant message AND goes
    quiet. Returns (reason, timed_out)."""
    while time.time() < deadline:
        if not drv.alive():
            return "process-exited", False
        if last_message_is_final(session_dir):
            activity = session_activity(session_dir)
            if activity and time.time() - activity >= quiet_s:
                return "idle", False
        time.sleep(2.0)
    return "timeout", True


def run_task(task_dir: Path, binary: str, run_id: str, timeout_s: float, quiet_s: float):
    spec = json.loads((task_dir / "task.json").read_text(encoding="utf-8"))
    tid = spec["id"]
    tag = f"eval-{run_id}-{tid}"
    world = harness.World(tag)
    shutil.copytree(task_dir / "fixture", world.ws, dirs_exist_ok=True)

    session_id = f"eval-{tid}-{run_id}"
    session_dir = Path(world.home) / ".phimint" / "sessions" / session_id
    mock = types.SimpleNamespace(port=0)

    t0 = time.time()
    timed_out = False
    try:
        pid, fd, slave = harness.spawn(binary, world, mock, session_id)
        drv = harness.Driver(pid, fd, slave)
        if not harness.boot_ok(drv):
            print(f"[{tid}] boot failed — see {world.out}", file=sys.stderr)
            drv.dump(world, "boot-failed")
            drv.quit()
            return None
        drv.type(spec["prompt"])
        drv.key(drv.ENTER)
        reason, timed_out = wait_done(drv, session_dir, t0 + timeout_s, quiet_s)
        print(f"[{tid}] turn finished ({reason})")
        drv.quit()
    finally:
        duration = time.time() - t0

    return {
        "id": tid,
        "task_dir": str(task_dir),
        "session_dir": str(session_dir),
        "workspace": world.ws,
        "duration_s": round(duration, 1),
        "timed_out": timed_out,
    }


def score_one(row, score_bin):
    out = subprocess.run(
        [score_bin, "score", "--task", row["task_dir"],
         "--session", row["session_dir"], "--workspace", row["workspace"]],
        capture_output=True, text=True)
    if out.returncode != 0:
        print(f"[{row['id']}] scoring failed: {out.stderr.strip()}", file=sys.stderr)
        return None
    return json.loads(out.stdout)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--binary", required=True)
    ap.add_argument("--score-bin", required=True)
    ap.add_argument("--tasks", default="all", help="comma list of task ids or dirs, default all")
    ap.add_argument("--out", default=None, help="report path (default evals/out/<date>.json)")
    ap.add_argument("--run-id", default=None)
    ap.add_argument("--timeout-scale", type=float, default=1.0)
    ap.add_argument("--quiet", type=float, default=15.0)
    args = ap.parse_args()

    binary = str(Path(args.binary).resolve())
    score_bin = str(Path(args.score_bin).resolve())
    run_id = args.run_id or time.strftime("%Y-%m-%d-%H%M%S")
    date = run_id[:10]
    out_path = Path(args.out) if args.out else EVALS_DIR / "out" / f"{date}.json"

    all_tasks = sorted(d for d in (EVALS_DIR / "tasks").iterdir() if d.is_dir())
    if args.tasks != "all":
        want = {t.strip() for t in args.tasks.split(",") if t.strip()}
        all_tasks = [d for d in all_tasks if d.name in want or d.name.split("-")[0] in want]
        if not all_tasks:
            raise SystemExit(f"no tasks match {args.tasks!r}")
    print(f"evals run {run_id}: {len(all_tasks)} tasks, binary {binary}")

    parts = EVALS_DIR / "out" / "parts"
    parts.mkdir(parents=True, exist_ok=True)
    manifest_path = parts / f"{run_id}.manifest.json"
    rows = []
    for task_dir in all_tasks:
        spec = json.loads((task_dir / "task.json").read_text(encoding="utf-8"))
        timeout_s = spec.get("timeout_s", 300) * args.timeout_scale
        row = run_task(task_dir, binary, run_id, timeout_s, args.quiet)
        if row is None:
            continue
        rows.append(row)
        manifest_path.write_text(json.dumps(rows, indent=2), encoding="utf-8")
        score = score_one(row, score_bin)
        if score is not None:
            print(f"[{row['id']}] pass={score['pass']} calls={score['tool_calls']}"
                  f"/{score['budget']} violations={score['violation_events']}"
                  f" {dict(score['violations'])}")

    subprocess.run(
        [score_bin, "batch", "--manifest", str(manifest_path),
         "--out", str(out_path), "--date", date],
        check=True)
    print(f"report: {out_path}\nmanifest: {manifest_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
