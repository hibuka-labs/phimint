#!/usr/bin/env python3
"""Harvest human-pk run records into one summary table (P0 产物, 免侵入).

Reads a runs.csv (see notes/tools-improve/human-pk-p0/RUNBOOK.md) and joins
each row with the usage its session actually recorded:

- P1/P2 rows (phimint): `~/.phimint/sessions/<session_ref>/session_metrics.json`
- P3 rows (Claude Code): the session `.jsonl` under `~/.claude/projects/`
  (`session_ref` = file name or unique fragment; empty = searched by mtime
  window is not attempted — fill it in).

Output: <out>.md (readable) and <out>.csv (the same numbers).

usage: python3 harvest_human_pk.py RUNS.csv OUT
"""

import csv
import json
import os
import sys
from pathlib import Path

HOME = Path.home()
PHIMINT_SESSIONS = HOME / ".phimint" / "sessions"
CC_PROJECTS = HOME / ".claude" / "projects"


def phimint_usage(session_ref: str) -> dict:
    metrics = PHIMINT_SESSIONS / session_ref / "session_metrics.json"
    if not metrics.exists():
        return {"error": f"no metrics at {metrics}"}
    m = json.loads(metrics.read_text())
    return {
        "model": m.get("model", ""),
        "input_tokens": m.get("total_input_tokens", 0),
        "output_tokens": m.get("total_output_tokens", 0),
        "tool_calls": m.get("total_tool_calls", 0),
        "turns": m.get("total_turns", 0),
        "duration_ms": m.get("total_duration_ms", 0),
    }


def cc_usage(session_ref: str) -> dict:
    hits = list(CC_PROJECTS.rglob("*.jsonl")) if not session_ref else [
        p for p in CC_PROJECTS.rglob("*.jsonl") if session_ref in p.name
    ]
    if not hits:
        return {"error": f"no jsonl matching {session_ref!r}"}
    path = max(hits, key=lambda p: p.stat().st_mtime)
    inp = out = tool_calls = 0
    model = ""
    for line in path.read_text().splitlines():
        try:
            row = json.loads(line)
        except json.JSONDecodeError:
            continue
        if row.get("type") != "assistant":
            continue
        msg = row.get("message") or {}
        usage = msg.get("usage") or {}
        inp += usage.get("input_tokens", 0) or 0
        out += usage.get("output_tokens", 0) or 0
        tool_calls += len(msg.get("content") and [
            b for b in msg["content"] if isinstance(b, dict) and b.get("type") == "tool_use"
        ] or [])
        model = model or msg.get("model", "")
    return {
        "model": model,
        "input_tokens": inp,
        "output_tokens": out,
        "tool_calls": tool_calls,
        "turns": "",
        "duration_ms": "",
    }


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    runs_csv, out = Path(sys.argv[1]), Path(sys.argv[2])
    rows = list(csv.DictReader(runs_csv.open()))
    harvested = []
    for row in rows:
        arm = row.get("arm", "")
        ref = row.get("session_ref", "").strip()
        usage = (
            phimint_usage(ref)
            if arm in ("P1", "P2")
            else cc_usage(ref)
        )
        harvested.append({**row, **usage})

    fields = [
        "task", "arm", "order", "acceptance_pass", "interventions",
        "model", "input_tokens", "output_tokens", "tool_calls", "turns",
        "duration_ms", "notes", "error",
    ]
    with out.with_suffix(".csv").open("w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=fields, extrasaction="ignore")
        w.writeheader()
        w.writerows(harvested)

    head = "| " + " | ".join(fields) + " |"
    sep = "|" + "---|" * len(fields)
    lines = [head, sep]
    for r in harvested:
        lines.append("| " + " | ".join(str(r.get(k, "")) for k in fields) + " |")
    out.with_suffix(".md").write_text("\n".join(lines) + "\n")
    print(f"wrote {out.with_suffix('.md')} and {out.with_suffix('.csv')} ({len(harvested)} rows)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
