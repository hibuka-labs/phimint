#!/usr/bin/env python3
"""phimint 会话日志检索工具（仅依赖 Python 3 标准库）。

会话目录 `~/.phimint/sessions/<id>/` 下的日志按类型分文件；本工具只读
「真相层」——`messages.jsonl`（对话）、`session_meta.json`、`session_metrics.json`
——不碰 `frames.txt` / `perf.log` / `session.log` 那些逐帧噪声，所以检索结果
不会被刷屏。

  list                    列出会话（时间 / 模型 / 轮数 / 标题）
  search "<关键词>"        跨会话全文搜索对话，命中处给出会话 / 序号 / 角色
  show <session_id>       渲染某会话的完整对话

目录默认取环境变量 PHIMINT_SESSIONS，否则 ~/.phimint/sessions；也可用 --dir 覆盖。
"""

import argparse
import glob
import json
import os
import sys


def default_dir():
    env = os.environ.get("PHIMINT_SESSIONS")
    if env:
        return env
    return os.path.join(os.path.expanduser("~"), ".phimint", "sessions")


def read_json(path):
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return {}


def session_dirs(root):
    return sorted(d for d in glob.glob(os.path.join(root, "*")) if os.path.isdir(d))


def load_messages(d):
    """读 messages.jsonl，返回 [{"User": {...}}, ...]；坏行跳过。"""
    path = os.path.join(d, "messages.jsonl")
    out = []
    if not os.path.exists(path):
        return out
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                out.append(json.loads(line))
            except ValueError:
                continue
    return out


def role_and_text(obj):
    """把一条 message 拆成 (role, 可读文本)。文本含 content 与 tool_calls 摘要。"""
    if not isinstance(obj, dict) or not obj:
        return "?", ""
    role = next(iter(obj))
    body = obj[role]
    if not isinstance(body, dict):
        return role, str(body)
    parts = []
    content = body.get("content")
    if content:
        parts.append(content)
    for tc in body.get("tool_calls") or []:
        name = tc.get("name", "?")
        args = tc.get("arguments", "")
        parts.append(f"[tool_call {name}] {args}")
    return role, "\n".join(parts)


def first_user_text(msgs):
    for obj in msgs:
        role, text = role_and_text(obj)
        if role == "User" and text:
            return text.strip()
    return ""


def sid_of(d, meta):
    return meta.get("session_id") or os.path.basename(d)


def clip(text, width):
    text = " ".join(text.split())
    if width and len(text) > width:
        return text[: width - 1] + "…"
    return text


def snippet(text, keyword, width=120):
    """截取命中关键词前后的一段，便于一眼看到上下文。"""
    flat = " ".join(text.split())
    low = flat.lower()
    pos = low.find(keyword.lower())
    if pos < 0:
        return clip(flat, width)
    half = max(0, (width - len(keyword)) // 2)
    start = max(0, pos - half)
    end = min(len(flat), pos + len(keyword) + half)
    prefix = "…" if start > 0 else ""
    suffix = "…" if end < len(flat) else ""
    return f"{prefix}{flat[start:end]}{suffix}"


def resolve_session(root, arg):
    """按完整目录名或唯一子串定位会话目录（`f1e4468f` 也能命中 `20261206_f1e4468f`）。"""
    dirs = session_dirs(root)
    exact = [d for d in dirs if os.path.basename(d) == arg]
    if exact:
        return exact[0]
    matched = [d for d in dirs if arg in os.path.basename(d)]
    if len(matched) == 1:
        return matched[0]
    if len(matched) > 1:
        names = ", ".join(os.path.basename(d) for d in matched)
        sys.exit(f"session '{arg}' 匹配多个: {names}")
    sys.exit(f"session '{arg}' 不存在")


def cmd_list(root, args):
    dirs = session_dirs(root)
    if not dirs:
        sys.exit(f"没有会话: {root}")
    rows = []
    for d in dirs:
        meta = read_json(os.path.join(d, "session_meta.json"))
        metrics = read_json(os.path.join(d, "session_metrics.json"))
        sid = sid_of(d, meta)
        title = meta.get("title") or first_user_text(load_messages(d))
        rows.append(
            (
                meta.get("created_at", "")[:19],
                sid,
                str(metrics.get("model", "-")),
                str(metrics.get("total_turns", "-")),
                clip(title, args.width) or "(无标题)",
            )
        )
    rows.sort(reverse=True)  # 最新的在前
    if args.limit:
        rows = rows[: args.limit]
    for created, sid, model, turns, title in rows:
        print(f"{created:19}  {sid:20}  {model:16}  turns={turns:>3}  {title}")


def cmd_search(root, args):
    keyword = args.keyword
    low = keyword.lower()
    hits = 0
    for d in sorted(session_dirs(root), reverse=True):
        meta = read_json(os.path.join(d, "session_meta.json"))
        sid = sid_of(d, meta)
        title = meta.get("title") or ""
        if title and low in title.lower():
            print(f"{sid}  [title]  {title}")
            hits += 1
        for i, obj in enumerate(load_messages(d), 1):
            role, text = role_and_text(obj)
            if text and low in text.lower():
                print(f"{sid}  #{i:<4} {role:<9} {snippet(text, keyword, args.width)}")
                hits += 1
                if args.limit and hits >= args.limit:
                    print(f"… 命中达到上限 {args.limit}")
                    return
    if hits == 0:
        print(f"未命中: {keyword}")


def cmd_show(root, args):
    d = resolve_session(root, args.session)
    meta = read_json(os.path.join(d, "session_meta.json"))
    msgs = load_messages(d)
    print(f"# {sid_of(d, meta)}  {meta.get('title', '')}")
    print(f"# cwd: {meta.get('cwd', '-')}  created: {meta.get('created_at', '-')[:19]}")
    if not msgs:
        print("(没有 messages.jsonl)")
        return
    for i, obj in enumerate(msgs, 1):
        role, text = role_and_text(obj)
        print(f"\n── #{i} {role} ──")
        print(text if args.full else clip(text, args.width))


def main():
    parser = argparse.ArgumentParser(
        description="phimint 会话日志检索（只读 messages.jsonl 等真相层）",
    )
    parser.add_argument("--dir", default=default_dir(), help="会话目录（默认 $PHIMINT_SESSIONS 或 ~/.phimint/sessions）")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_list = sub.add_parser("list", help="列出会话")
    p_list.add_argument("--limit", type=int, default=0, help="最多显示多少条（0=全部）")
    p_list.add_argument("--width", type=int, default=200, help="标题截断宽度（默认 200）")

    p_search = sub.add_parser("search", help="跨会话搜索对话")
    p_search.add_argument("keyword", help="关键词")
    p_search.add_argument("--limit", type=int, default=0, help="最多命中多少条（0=全部）")
    p_search.add_argument("--width", type=int, default=200, help="片段截断宽度（默认 200）")

    p_show = sub.add_parser("show", help="渲染某会话的完整对话")
    p_show.add_argument("session", help="会话 id（可给唯一前缀）")
    p_show.add_argument("--full", action="store_true", help="不截断，打印完整文本")
    p_show.add_argument("--width", type=int, default=200, help="每条文本截断宽度（默认 200）")

    args = parser.parse_args()
    root = args.dir
    if not os.path.isdir(root):
        sys.exit(f"目录不存在: {root}")
    if args.cmd == "list":
        cmd_list(root, args)
    elif args.cmd == "search":
        cmd_search(root, args)
    elif args.cmd == "show":
        cmd_show(root, args)


if __name__ == "__main__":
    main()
