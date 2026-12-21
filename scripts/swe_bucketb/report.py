"""Assemble the per-instance results table from phase A (runs) and phase B (verdicts)."""
import json
import os
import sys

LOGS = os.path.expanduser("~/swe-envs/_logs")
MAN = json.load(open(os.path.expanduser("~/swe-envs/MANIFEST.json")))


def phase_a():
    rows = {}
    p = os.path.join(LOGS, "_phaseA.tsv")
    if not os.path.exists(p):
        return rows
    for line in open(p):
        parts = line.rstrip("\n").split("\t")
        if len(parts) < 6:
            continue
        iid, rc, wall, patch_bytes, files, sid = parts[:6]
        rows[iid] = {
            "rc": rc,
            "wall": int(wall),
            "patch_bytes": int(patch_bytes),
            "files": int(files),
            "session_id": sid,
        }
    return rows


def metrics(sid):
    if not sid:
        return {}
    p = os.path.expanduser(f"~/.phimint/sessions/{sid}/session_metrics.json")
    if not os.path.exists(p):
        return {}
    try:
        d = json.load(open(p))
    except Exception:
        return {}
    return d


def session_meta(sid):
    if not sid:
        return {}
    p = os.path.expanduser(f"~/.phimint/sessions/{sid}/session_meta.json")
    if not os.path.exists(p):
        return {}
    try:
        return json.load(open(p))
    except Exception:
        return {}


def main():
    a = phase_a()
    order = list(MAN.keys())
    rows = []
    for iid in order:
        vpath = os.path.join(LOGS, f"{iid}.verdict.json")
        verdict = {}
        if os.path.exists(vpath):
            try:
                verdict = json.load(open(vpath))
            except Exception:
                verdict = {"error": "unreadable verdict"}
        ra = a.get(iid, {})
        sid = ra.get("session_id", "")
        met = metrics(sid)
        turns = met.get("total_turns")
        if turns is None:
            t = met.get("turns")
            turns = len(t) if isinstance(t, list) else None
        think = met.get("total_thinking_tokens")
        tools = met.get("total_tool_calls")
        rows.append(
            {
                "instance": iid,
                "patch_nonempty": (ra.get("patch_bytes", 0) > 0),
                "resolved": verdict.get("resolved"),
                "f2p_ok": (
                    f"{len(verdict.get('f2p_success', []))}/{verdict.get('f2p_total', len(MAN[iid]['FAIL_TO_PASS']))}"
                    if verdict
                    else "-"
                ),
                "p2p_broken": len(verdict.get("p2p_broken", [])) if verdict else "-",
                "wall_s": ra.get("wall", "-"),
                "turns": turns if turns is not None else "-",
                "think": think if think is not None else "-",
                "tools": tools if tools is not None else "-",
                "files": ra.get("files", "-"),
                "patch_bytes": ra.get("patch_bytes", "-"),
                "session_id": sid,
                "infra_failure": verdict.get("infra_failure"),
                "infra_failure_reason": verdict.get("infra_failure_reason"),
                "f2p_failure": verdict.get("f2p_failure", []),
            }
        )

    hdr = (
        "| instance | patch 非空 | F2P 绿 | P2P 坏 | 判定 | 轮数 | 工具调用 | think tok | 墙钟s | 改动文件 | session_id |",
        "|---|---|---|---|---|---|---|---|---|---|---|",
    )
    out = list(hdr)
    for r in rows:
        if r["resolved"] is True:
            verdict = "✅ WIN"
        elif r["resolved"] is False:
            verdict = "❌ FAIL"
        else:
            verdict = "— 未判"
        out.append(
            "| {instance} | {pe} | {f2p_ok} | {p2p_broken} | {verdict} | {turns} | {tools} | {think} | {wall_s} | {files} | {session_id} |".format(
                pe="是" if r["patch_nonempty"] else "否",
                verdict=verdict,
                **r,
            )
        )
    print("\n".join(out))
    n_win = sum(1 for r in rows if r["resolved"] is True)
    n_judged = sum(1 for r in rows if r["resolved"] is not None)
    print(f"\n合计：判定 {n_judged}/12，WIN {n_win}")
    json.dump(rows, open(os.path.join(LOGS, "_table.json"), "w"), indent=1)


if __name__ == "__main__":
    main()
