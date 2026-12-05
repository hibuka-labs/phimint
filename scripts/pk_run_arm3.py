#!/usr/bin/env python3
"""Run the P3 (Claude Code) arm of the human-pk full run, headless.

One task per call: `pk_run_arm3.py t01 [t02 ...]`. Each run gets a FRESH
workspace (a stale workspace is how T02 once ran against T10's code), the
task text is fed verbatim, and the task's objective checks run afterwards.
Results append to notes/tools-improve/human-pk-full/runs.csv.

The checks judge BEHAVIOUR, never implementation shape — three times this
project's own acceptance greps punished a correct solution for not matching
the shape we had imagined (chars() / a single fn format_cents / 10000).
"""

import csv
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import time

REPO = pathlib.Path(__file__).resolve().parents[1]
PACK = REPO / "notes" / "tools-improve" / "human-pk-full"
FIXTURES = PACK / "fixtures"
CHECKS = PACK / "checks"
CC_PROJECTS = pathlib.Path.home() / ".claude" / "projects"

# Task text: verbatim from the generator spec (single source of truth).
TASK_TEXT = json.loads(
    (REPO / "notes" / "tools-improve" / "human-pk-full" / "tasks.json").read_text()
)


def sh(cmd: str, cwd: pathlib.Path) -> tuple[int, str]:
    p = subprocess.run(cmd, shell=True, cwd=cwd, capture_output=True, text=True)
    return p.returncode, (p.stdout + p.stderr)


def first_test_result(work: pathlib.Path) -> str:
    _, out = sh("cargo test 2>&1 | grep 'test result' | head -1", work)
    return out.strip()


def passed_count(first_line: str) -> int:
    m = re.search(r"(\d+) passed", first_line)
    return int(m.group(1)) if m else 0


def failed_count(first_line: str) -> int:
    m = re.search(r"(\d+) failed", first_line)
    return int(m.group(1)) if m else 0


def checks_for(task: str, work: pathlib.Path) -> tuple[bool, str]:
    """The objective acceptance for one task. Behaviour only."""
    first = first_test_result(work)
    if "FAILED" in first or failed_count(first) > 0:
        return False, f"cargo test: {first}"
    ok = passed_count(first)
    notes = [first]
    if task == "t01" and ok < 1:
        return False, f"expected 1 passed, got {first}"
    if task == "t02" and ok < 4:
        return False, f"expected >=4 passed, got {first}"
    if task == "t03":
        _, out = sh(
            "awk '/fn parse_duration/{f=1} f&&/^}$/{exit} f' src/lib.rs | grep -c unwrap", work
        )
        if out.strip() != "0":
            return False, "unwrap left inside parse_duration"
        notes.append("no unwrap in fn")
    if task == "t04":
        _, out = sh("grep -q 'MAX_RETRIES: u32 = 3' src/lib.rs", work)
        if out and "MAX_RETRIES" not in out and not (work / "src/lib.rs").exists():
            return False, "MAX_RETRIES not 3"
        rc, _ = sh("grep -q 'MAX_RETRIES: u32 = 3' src/lib.rs", work)
        if rc != 0:
            return False, "MAX_RETRIES is not 3"
        notes.append("MAX_RETRIES=3")
    if task == "t05":
        rc1, _ = sh("test -f src/math/scale.rs", work)
        rc2, _ = sh("grep -q 'fn scale' src/math/scale.rs", work)
        rc3, _ = sh("! grep -q 'fn scale' src/math/ops.rs", work)
        if rc1 or rc2 or rc3:
            return False, "scale not moved to src/math/scale.rs"
        notes.append("moved")
    if task == "t06" and ok < 2:
        return False, f"expected 2 passed, got {first}"
    if task == "t07":
        rc, _ = sh("grep -q 'pub fn slugify' src/lib.rs", work)
        count = len(re.findall(r"#\[test\]", (work / "src/lib.rs").read_text()))
        if rc != 0 or count < 4:
            return False, f"slugify missing or only {count} tests"
        notes.append(f"{count} tests")
    if task == "t08":
        (work / "tests").mkdir(exist_ok=True)
        shutil.copy(CHECKS / "t08-semantics.rs", work / "tests" / "semantics.rs")
        rc, out = sh("cargo test --test semantics 2>&1 | grep 'test result' | head -1", work)
        shutil.rmtree(work / "tests", ignore_errors=True)
        if rc != 0 or "FAILED" in out:
            return False, f"behaviour probe failed: {out}"
        notes.append("behaviour probe ok")
    if task == "t09":
        rc1, _ = sh("grep -q 'fn from_store' src/report.rs", work)
        rc2, _ = sh("grep -q 'impl.*Display' src/report.rs", work)
        if rc1 or rc2:
            return False, "from_store or Display missing"
        notes.append("report wired")
    if task == "t10":
        rc1, _ = sh("grep -q 'fn retry_with_backoff' src/backoff.rs", work)
        rc2, _ = sh("grep -q 'retry_with_backoff' src/client.rs", work)
        if rc1 or rc2:
            return False, "backoff/client wiring missing"
        notes.append("three steps")
    if task == "t11":
        rc1, _ = sh("test -f src/format.rs", work)
        rc2, _ = sh("grep -q 'format::format_cents' src/euro.rs", work)
        rc3, _ = sh("grep -q 'format::format_cents' src/usd.rs", work)
        if rc1 or rc2 or rc3:
            return False, "shared format not wired through"
        notes.append("shared impl")
    if task == "t12":
        (work / "tests").mkdir(exist_ok=True)
        shutil.copy(CHECKS / "t12-semantics.rs", work / "tests" / "semantics.rs")
        rc, out = sh("cargo test --test semantics 2>&1 | grep 'test result' | head -1", work)
        shutil.rmtree(work / "tests", ignore_errors=True)
        if rc != 0 or "FAILED" in out:
            return False, f"semantics probe failed: {out}"
        notes.append("semantics identical")
    return True, "; ".join(notes)


def newest_cc_session(work: pathlib.Path) -> str:
    slug = "-private-tmp-" + str(work).lstrip("/").replace("/", "-")
    d = CC_PROJECTS / slug
    if not d.is_dir():
        return ""
    files = sorted(d.glob("*.jsonl"), key=lambda p: p.stat().st_mtime)
    return files[-1].name if files else ""


def main() -> int:
    tasks = sys.argv[1:] or [f"t{i:02d}" for i in range(1, 13)]
    ledger = PACK / "runs.csv"
    for task in tasks:
        work = pathlib.Path(f"/tmp/pk-{task}-P3")
        if work.exists():
            shutil.rmtree(work)
        shutil.copytree(FIXTURES / task, work)
        sh("git init -q .", work)
        started = time.time()
        proc = subprocess.run(
            [
                "claude", "-p", TASK_TEXT[task],
                "--dangerously-skip-permissions",
            ],
            cwd=work, capture_output=True, text=True, timeout=900,
        )
        elapsed = time.time() - started
        passed, detail = checks_for(task, work)
        ref = newest_cc_session(work)
        row = [
            task.upper().replace("T", "T"), "P3", "", ref,
            "yes" if passed else "no", "0", "mimo-v2.6-pro",
            f"headless; {elapsed:.0f}s wall; {detail}",
        ]
        with ledger.open("a") as f:
            csv.writer(f).writerow(row)
        print(f"{task}: {'PASS' if passed else 'FAIL'} ({elapsed:.0f}s) {detail[:120]}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
