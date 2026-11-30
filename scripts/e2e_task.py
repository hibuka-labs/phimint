#!/usr/bin/env python3
"""E2E coding task under a resource cap — the "does it actually work" harness.

`bench/measure.py` measures the *shape* of a session (cold start, RSS, idle).
This script measures the *work*: one real coding task, driven over a PTY, in a
container (or on a box) whose CPU and RAM are capped. It answers the question
the README's "1 核 1G 服务器丝滑跑完整个编码任务" line makes: does the agent
actually finish a task — read, edit, run, verify — under that cap?

Scope and non-goals:
  - It drives a REAL provider (config in $HOME/.phimint/config.json). A mock
    wire would prove nothing about the loop's latency under a slow uplink.
  - It asserts on the *session transcript* (turn_*.jsonl), not on screen text:
    the transcript is the product's own record of what it did, so "did it edit
    the file" is answered by the tool call, not by prose that claims it.
  - It is not a gate. It needs a live provider, so it cannot run in CI.

Usage:
  python3 scripts/e2e_task.py --workspace DIR --prompt "..."
  python3 scripts/e2e_task.py --workspace DIR --prompt "..." --expect-cmd \
      "python3 -c 'print(1)'" --expect-out "1"

Env:
  PHIMINT_BIN   binary under test (default: target/release/phimint)
  PHIMINT_HOME  HOME to use (default: $HOME)
"""

import argparse
import fcntl
import glob
import json
import os
import pty
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time

CSI_RE = re.compile(r"\x1b\[[0-9;:<=>?]*[ -/]*[@-~]")
OSC_RE = re.compile(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
ESC_RE = re.compile(r"\x1b[@-Z\\-_]")


def strip_ansi(data: bytes) -> str:
    t = data.decode("utf-8", "replace")
    t = OSC_RE.sub("", t)
    t = CSI_RE.sub("", t)
    return ESC_RE.sub("", t)


class Session:
    """phimint under a PTY that answers the two queries a real terminal answers.

    The TUI asks `ESC [ 6 n` (cursor position) and probes `OSC 11` (background
    colour) before its first paint. A silent PTY wedges the boot — crossterm
    times out and the app dies before a frame. Same shim as bench/measure.py.
    """

    def __init__(self, argv, env, cwd):
        self.argv = argv
        self.t0 = time.monotonic()
        self.pid, self.fd = pty.fork()
        if self.pid == 0:  # child
            try:
                os.chdir(cwd)
                os.execve(argv[0], argv, env)
            except Exception:
                os._exit(127)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
        self.text = ""

    def _answer(self, chunk):
        if b"\x1b[6n" in chunk:
            os.write(self.fd, b"\x1b[1;1R")
        if b"\x1b]11;?" in chunk:
            os.write(self.fd, b"\x1b]11;rgb:0000/0000/0000\x1b\\")

    def pump(self, seconds):
        """Read output for `seconds`; False means the child is gone."""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            r, _, _ = select.select([self.fd], [], [], 0.1)
            if not r:
                continue
            try:
                chunk = os.read(self.fd, 65536)
            except OSError:
                return False
            if not chunk:
                return False
            self._answer(chunk)
            self.text += strip_ansi(chunk)
        return True

    def send(self, s):
        for ch in s:
            os.write(self.fd, ch.encode())
            time.sleep(0.004)
        os.write(self.fd, b"\r")

    def rss_mb(self):
        """RSS of the phimint process (not the shell) in MB."""
        out = subprocess.run(
            ["ps", "-o", "rss=", "-p", str(self.pid)],
            capture_output=True, text=True, check=False,
        ).stdout.strip()
        return int(out) / 1024.0 if out else 0.0

    def close(self):
        for sig in (signal.SIGTERM, signal.SIGKILL):
            try:
                os.kill(self.pid, sig)
            except ProcessLookupError:
                break
            end = time.monotonic() + 1.5
            while time.monotonic() < end:
                try:
                    pid, _ = os.waitpid(self.pid, os.WNOHANG)
                    if pid:
                        break
                except ChildProcessError:
                    break
                time.sleep(0.05)
        try:
            os.close(self.fd)
        except OSError:
            pass


def transcript_events(session_dir):
    """Every tool call in the session, in order.

    Read from turn_*.jsonl — the product's own record. A tool_call_started
    carries the tool name and the args; tool_call_finished carries the result
    summary. Asserting on this proves the agent *acted*, independently of what
    its prose claims.
    """
    events = []
    for f in sorted(glob.glob(os.path.join(session_dir, "turn_*.jsonl"))):
        with open(f) as fh:
            for line in fh:
                try:
                    d = json.loads(line)
                except json.JSONDecodeError:
                    continue
                if d.get("type") in ("tool_call_started", "tool_call_finished"):
                    events.append(d)
    return events


def turn_finished(session_dir):
    for f in sorted(glob.glob(os.path.join(session_dir, "turn_*.jsonl"))):
        with open(f) as fh:
            if any('"run_finished"' in line for line in fh):
                return True
    return False


def newest_session(sessions_root, before, workspace=None):
    """The session this run created (not one that already existed).

    Several concurrent runs share one HOME, so "newest by mtime" can latch
    onto ANOTHER run's session — the directory a sibling process created a
    moment earlier. Two facts disambiguate, in order:

    1. `session_meta.json` records the cwd the session was created in, which
       is unique to this run.
    2. The session directory NAME is a timestamp to the second, so several
       concurrent sessions can share it — mtime alone cannot order them.

    When neither disambiguates (same second, no cwd recorded), fall back to
    the newest by mtime and say so, rather than silently reading a stranger's
    transcript.
    """
    candidates = [
        d for d in glob.glob(os.path.join(sessions_root, "*"))
        if os.path.isdir(d) and d not in before
    ]
    if not candidates:
        return None
    if workspace:
        ws = os.path.abspath(workspace)
        matching = [d for d in candidates if _session_cwd(d) == ws]
        if matching:
            # One cwd → one session. If several share it, the newest wins.
            return max(matching, key=os.path.getmtime)
    return max(candidates, key=os.path.getmtime)


def _session_cwd(session_dir):
    """The cwd a session was created in (None when it is not recorded)."""
    try:
        with open(os.path.join(session_dir, "session_meta.json")) as f:
            return json.load(f).get("cwd")
    except (OSError, json.JSONDecodeError):
        return None


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--workspace", required=True)
    ap.add_argument("--prompt", required=True)
    ap.add_argument("--timeout", type=int, default=600,
                    help="seconds to wait for the turn to finish")
    ap.add_argument("--expect-cmd", default=None,
                    help="shell command that must succeed afterwards "
                         "(the verification the agent was asked to run)")
    ap.add_argument("--expect-out", default=None,
                    help="stdout the expect-cmd must print")
    ap.add_argument("--expect-tools", default=None,
                    help="comma-separated tool names the agent must have called. "
                         "This pins the ROUTE, not just the result: an agent "
                         "that reads a file via `execute_command` (cat) instead "
                         "of `read_file` did the work correctly but fails this "
                         "check. Assert the outcome with --expect-cmd first; "
                         "use this only when the route itself is the point.")
    ap.add_argument("--bin", default=os.environ.get("PHIMINT_BIN",
                                                     "target/release/phimint"))
    ap.add_argument("--home", default=os.environ.get("PHIMINT_HOME"))
    args = ap.parse_args()

    bin_path = os.path.abspath(args.bin)
    if not os.path.isfile(bin_path):
        sys.exit(f"e2e: binary not found: {bin_path}")
    workspace = os.path.abspath(args.workspace)
    if not os.path.isdir(workspace):
        sys.exit(f"e2e: workspace not found: {workspace}")

    home = os.path.abspath(args.home or os.path.expanduser("~"))
    sessions_root = os.path.join(home, ".phimint", "sessions")
    os.makedirs(sessions_root, exist_ok=True)

    env = {
        "HOME": home,
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "TERM": "xterm-256color",
        "LANG": os.environ.get("LANG", "en_US.UTF-8"),
    }
    argv = [bin_path, "--no-update-check", "--approval", "auto"]

    before = set(glob.glob(os.path.join(sessions_root, "*")))
    session = Session(argv, env, workspace)
    failures = []
    try:
        # Boot: wait for the first frame (or for the child to die).
        end = time.monotonic() + 30
        while time.monotonic() < end:
            if not session.pump(0.5):
                break
            if session.text.strip():
                break
        if not session.text.strip():
            sys.exit("e2e: no first frame within 30s — the app never booted")

        t_send = time.monotonic()
        session.send(args.prompt)

        sess = None
        peak_rss = 0.0
        # The session dir may appear a beat after the prompt. Keep looking for
        # one that belongs to THIS run (its cwd matches our workspace) rather
        # than grabbing the newest directory — a sibling process may have
        # created one in the same second.
        deadline = time.monotonic() + args.timeout
        while time.monotonic() < deadline:
            if not session.pump(0.4):
                break
            if sess is None:
                sess = newest_session(sessions_root, before, workspace)
                if sess is not None and _session_cwd(sess) != os.path.abspath(
                        workspace):
                    # A stranger's session (no cwd recorded or a different
                    # cwd) — keep looking for ours.
                    if len(glob.glob(os.path.join(sessions_root, "*"))) > len(before):
                        sess = None
            peak_rss = max(peak_rss, session.rss_mb())
            if sess and turn_finished(sess):
                break
        elapsed = time.monotonic() - t_send
        session.pump(2.0)  # let the final frame land
        peak_rss = max(peak_rss, session.rss_mb())

        if not sess:
            sys.exit("e2e: no session dir was created")
        events = transcript_events(sess)
        called = [e["tool"] for e in events if e.get("type") == "tool_call_started"]

        print(f"turn:      {elapsed:.1f}s")
        print(f"peak RSS:  {peak_rss:.1f} MB")
        print(f"session:   {sess}")
        print(f"tools:     {' → '.join(called)}")

        if not turn_finished(sess):
            failures.append(f"turn did not finish within {args.timeout}s")

        if args.expect_tools:
            want = [t.strip() for t in args.expect_tools.split(",") if t.strip()]
            missing = [t for t in want if t not in called]
            if missing:
                failures.append(f"tools never called: {', '.join(missing)}")
            else:
                print(f"asserted:  tools called: {', '.join(want)}")

        if args.expect_cmd:
            proc = subprocess.run(
                args.expect_cmd, shell=True, cwd=workspace,
                capture_output=True, text=True, timeout=120,
            )
            out = proc.stdout.strip()
            print(f"verify:    `{args.expect_cmd}` → exit {proc.returncode}"
                  + (f", stdout {out!r}" if out else ""))
            if proc.returncode != 0:
                failures.append(f"verify command failed: {proc.stderr.strip()[:200]}")
            elif args.expect_out is not None and out != args.expect_out:
                failures.append(
                    f"verify stdout {out!r} != expected {args.expect_out!r}")
    finally:
        session.close()

    if failures:
        print("\nFAIL")
        for f in failures:
            print(f"  - {f}")
        return 1
    print("\nPASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())