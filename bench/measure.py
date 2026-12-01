#!/usr/bin/env python3
"""Measurement core for bench/run.sh (design: notes/competitor-improve/
H-readme-landing.md §3.2 for the bench metrics, A-arch-quality.md §3.3 for the
coverage caliber — the coverage entry point is bench/coverage.sh).

Emits one JSON + one Markdown report per run. Both carry the reproducibility
footnote (host CPU / RAM / OS, date, N per metric, binary identity) so any
number can be traced back to the machine and run that produced it.

Caliber (the three-layer rule, spelled out in bench/README.md):
  1. README publishes phimint's ABSOLUTE numbers only — never a competitor's
     name, never a ranking.
  2. Comparison runs go to the internal ledger (bench/out/internal/, generated,
     never committed) via BENCH_COMPARE_BIN.
  3. No wall-clock rankings anywhere: agent behavior differs per task, so raw
     speed says nothing about quality.

No self-invented token formulas: the token metric is an interface over measured
usage (see token_account) — estimation stays at its single source
(phi-kernel-tools' `estimate_messages_tokens`).

Stdlib only: the bench must run on a bare machine with python3 + a built
phimint binary. macOS / Linux (pty + termios are Unix-only).
"""

import argparse
import fcntl
import gzip
import hashlib
import json
import os
import platform
import pty
import re
import select
import shutil
import signal
import statistics
import struct
import subprocess
import sys
import tempfile
import termios
import time

# ---------------------------------------------------------------------------
# Escape-sequence handling: telling "terminal init" writes from "first paint".
# ---------------------------------------------------------------------------

# CSI: ESC [ params intermediates final.  OSC: ESC ] ... BEL | ESC \.
# SS2/SS3/etc two-byte escapes.
CSI_RE = re.compile(r"\x1b\[[0-9;:<=>?]*[ -/]*[@-~]")
OSC_RE = re.compile(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
ESC_RE = re.compile(r"\x1b[@-Z\\-_]")


def _incomplete_escape_tail(data):
    """Return the byte tail that starts an escape sequence with no terminator
    yet, so paint detection never sees a half-eaten CSI as content."""
    esc = data.rfind(b"\x1b")
    if esc < 0:
        return b""
    tail = data[esc:]
    if tail.startswith(b"\x1b["):
        if re.fullmatch(rb"\x1b\[[0-9;:<=>?]*[ -/]*", tail):
            return tail
        return b""
    if tail.startswith(b"\x1b]"):
        if b"\x07" in tail or b"\x1b\\" in tail:
            return b""
        return tail
    if len(tail) == 1:
        return tail
    return b""


def _has_paint(data):
    """True when `data` (complete escapes only) carries visible content.

    Terminal init writes are pure control sequences (alt screen, DSR query,
    clear, cursor home); after stripping escapes they leave nothing. The
    banner frame leaves text / block glyphs."""
    text = data.decode("utf-8", "replace")
    text = OSC_RE.sub("", text)
    text = CSI_RE.sub("", text)
    text = ESC_RE.sub("", text)
    return bool(text.strip())


# ---------------------------------------------------------------------------
# PTY session with a minimal terminal emulator.
# ---------------------------------------------------------------------------

class PtySession:
    """Run the binary under a PTY and answer the two queries a real terminal
    answers instantly.

    Why the shim: the TUI asks `ESC [ 6 n` (cursor position) before its first
    paint. A bare PTY has nobody to answer, crossterm times out and the app
    dies with "The cursor position could not be read" — no frame, nothing to
    measure. We also answer the OSC 11 background probe (dark) so color-scheme
    auto-detection does not wait on a timeout.

    Window size is fixed at 40x120 (same as the notes/ PTY harnesses) so the
    frame layout is constant across runs.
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
        self.pending = b""
        self.first_paint_s = None
        self.frame_end_s = None
        self.total_bytes = 0

    # -- I/O ------------------------------------------------------------

    def _answer_queries(self, chunk):
        if b"\x1b[6n" in chunk:
            os.write(self.fd, b"\x1b[1;1R")
        if b"\x1b]11;?" in chunk:
            # dark background, ST-terminated
            os.write(self.fd, b"\x1b]11;rgb:0000/0000/0000\x1b\\")

    def _read_once(self, timeout):
        """b'' = nothing yet within `timeout`; None = EOF / child gone."""
        r, _, _ = select.select([self.fd], [], [], timeout)
        if not r:
            return b""
        try:
            chunk = os.read(self.fd, 65536)
            return chunk if chunk else None
        except OSError:
            return None

    def pump(self, seconds, on_paint_burst_end=None):
        """Read output for `seconds`, answering terminal queries.

        Records first-paint / frame-end timestamps as they happen (measured
        from exec). Returns early once the first frame's paint burst has
        ended (a 50ms quiet gap), so `wait_for_paint` costs one frame, not
        the full timeout."""
        deadline = time.monotonic() + seconds
        burst_open = False
        burst_last = None
        while time.monotonic() < deadline:
            chunk = self._read_once(timeout=0.05)
            now = time.monotonic()
            if chunk is None:
                break
            if not chunk:
                if burst_open and now - burst_last > 0.05:
                    burst_open = False
                    self.frame_end_s = burst_last - self.t0
                    if on_paint_burst_end is not None:
                        on_paint_burst_end()
                    return
                continue
            self.total_bytes += len(chunk)
            self._answer_queries(chunk)
            data = self.pending + chunk
            self.pending = _incomplete_escape_tail(data)
            body = data[: len(data) - len(self.pending)]
            if self.first_paint_s is None and _has_paint(body):
                self.first_paint_s = now - self.t0
                burst_open = True
            if burst_open:
                burst_last = now

    def wait_for_paint(self, timeout=10.0):
        """Pump until the first frame paints; returns (first_paint_s,
        frame_end_s or None). Raises on timeout — a silent startup is a bug
        in the harness (config missing? DSR unanswered?), never a number."""
        self.pump(timeout)
        if self.first_paint_s is None:
            raise RuntimeError(
                f"no first frame within {timeout}s (output {self.total_bytes} B) — "
                "check the binary runs `--no-update-check` under a PTY with a "
                "configured HOME"
            )
        return self.first_paint_s, self.frame_end_s

    def drain(self, seconds=0.1):
        """Keep the PTY buffer empty while the session idles (no timestamps)."""
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            chunk = self._read_once(timeout=0.02)
            if chunk is None:
                return
            if chunk:
                self._answer_queries(chunk)

    # -- sampling --------------------------------------------------------

    def ps_line(self):
        out = subprocess.run(
            ["ps", "-o", "%cpu=,rss=,time=", "-p", str(self.pid)],
            capture_output=True, text=True, check=False,
        ).stdout.strip()
        if not out:
            raise RuntimeError(f"pid {self.pid} is gone")
        cpu_s, rss_s, time_s = out.split()
        return float(cpu_s), int(rss_s), _parse_cputime(time_s)

    def close(self):
        for sig in (signal.SIGTERM, signal.SIGKILL):
            try:
                os.kill(self.pid, sig)
            except ProcessLookupError:
                break
            end = time.monotonic() + (1.0 if sig == signal.SIGTERM else 0.5)
            while time.monotonic() < end:
                try:
                    pid, _ = os.waitpid(self.pid, os.WNOHANG)
                    if pid:
                        break
                except ChildProcessError:
                    break
                time.sleep(0.02)
        try:
            os.close(self.fd)
        except OSError:
            pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


def _parse_cputime(s):
    """ps TIME field ('H:MM:SS.ss' / 'MM:SS.ss') → seconds."""
    parts = s.split(":")
    total = 0.0
    for p in parts:
        total = total * 60 + float(p)
    return total


# ---------------------------------------------------------------------------
# Run isolation: a fresh HOME + workspace per trial ("全新配置" in the design).
# ---------------------------------------------------------------------------

DUMMY_CONFIG = """\
{
  "base_url": "https://api.openai.com/v1",
  "api_key": "sk-bench-dummy",
  "main": "bench-dummy-model",
  "lite": "bench-dummy-model",
  "advanced": "bench-dummy-model"
}
"""


def make_fresh(base):
    home = tempfile.mkdtemp(prefix="home-", dir=base)
    work = tempfile.mkdtemp(prefix="work-", dir=base)
    cfg = os.path.join(home, ".phimint")
    os.makedirs(cfg)
    with open(os.path.join(cfg, "config.json"), "w") as f:
        f.write(DUMMY_CONFIG)
    return home, work


def clean_env(home):
    """Deliberately tiny env: HOME (fresh), PATH, TERM, LANG. Every PHIMINT_* /
    PHI_* variable is scrubbed so the host machine's own setup can never leak
    into a trial."""
    env = {
        "HOME": home,
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "TERM": "xterm-256color",
        "LANG": os.environ.get("LANG", "en_US.UTF-8"),
    }
    return env


# ---------------------------------------------------------------------------
# Metrics.  Each returns plain dicts/floats; reporting is separate.
# ---------------------------------------------------------------------------

def measure_cold_start(bin_path, n, base):
    """a. Cold start to first frame: exec → first paint byte, N runs, median.

    `--no-update-check` keeps the measurement free of network variance (the
    update check is background and not part of the first frame either way).
    frame_complete_ms (end of the first paint burst) is recorded as a
    secondary reading. No hyperfine needed — this is the self-implemented
    repeat-and-take-the-median runner the design asks for."""
    first, complete = [], []
    for _ in range(n):
        home, work = make_fresh(base)
        with PtySession([bin_path, "--no-update-check"], clean_env(home), work) as s:
            f_s, c_s = s.wait_for_paint(timeout=10.0)
        first.append(f_s * 1000.0)
        if c_s is not None:
            complete.append(c_s * 1000.0)
    return {
        "median": round(statistics.median(first), 1),
        "min": round(min(first), 1),
        "max": round(max(first), 1),
        "n": n,
        "samples_ms": [round(x, 1) for x in first],
        "frame_complete_median_ms": (
            round(statistics.median(complete), 1) if complete else None
        ),
    }


def measure_memory(bin_path, trials, sessions, base):
    """b. RSS: first session + marginal cost of each additional session.

    Sessions are CONCURRENT phimint processes sharing one fresh config home
    (that is what "each additional session" costs a user). First = RSS of the
    first process; marginal = (total RSS of K − first) / (K−1). Median over
    `trials` independent trials (fresh home each)."""
    rows = []
    for _ in range(trials):
        home, work = make_fresh(base)
        procs = []
        try:
            for _ in range(sessions):
                s = PtySession([bin_path, "--no-update-check"], clean_env(home), work)
                procs.append(s)  # tracked before wait: finally must reap it
                s.wait_for_paint(timeout=10.0)
            time.sleep(2.0)  # settle: let startup allocations finish
            rss_kb = [s.ps_line()[1] for s in procs]
        finally:
            for s in procs:
                s.close()
        first_mb = rss_kb[0] / 1024.0
        total_mb = sum(rss_kb) / 1024.0
        marginal_mb = (total_mb - first_mb) / (sessions - 1) if sessions > 1 else 0.0
        rows.append({
            "first_session_rss_mb": round(first_mb, 1),
            "per_additional_session_rss_mb": round(marginal_mb, 1),
            "sessions": sessions,
            "total_rss_mb": round(total_mb, 1),
        })
    return {
        "first_session_rss_mb": round(
            statistics.median(r["first_session_rss_mb"] for r in rows), 1),
        "per_additional_session_rss_mb": round(
            statistics.median(r["per_additional_session_rss_mb"] for r in rows), 1),
        "trials": trials,
        "samples": rows,
    }


def measure_binary_size(bin_path):
    """c. Binary size: what ships. gzip size is the download-size proxy
    (release archives are tar.gz / zip)."""
    data = open(bin_path, "rb").read()
    gz = len(gzip.compress(data, 6))
    return {
        "bytes": len(data),
        "mb": round(len(data) / (1024.0 * 1024.0), 1),
        "gzip_bytes": gz,
        "gzip_mb": round(gz / (1024.0 * 1024.0), 1),
        "sha256": hashlib.sha256(data).hexdigest(),
    }


def token_account(evals_dir):
    """d. Same-task token account — INTERFACE ONLY, no numbers this window.

    Depends on the A-arch evals task set (10 fixed tasks, A-arch-quality.md
    §3.2) which is not built yet. Contract when it lands: evals/out/*.json
    carry per-task MEASURED usage read from the session usage ledger
    (phi-telemetry session_metrics.json), and this metric aggregates those
    numbers.

    It will never estimate: token estimation has a single source of truth
    (phi-kernel-tools' `estimate_messages_tokens`, the estimator the context
    rotation already runs on), and a second formula here would drift from it.
    """
    pending = {
        "status": "pending",
        "depends_on": "A-arch evals task set (A-arch-quality.md §3.2)",
        "evals_dir": evals_dir,
        "source_when_live": "measured usage per eval task (session usage ledger)",
        "estimation": "none — single source stays phi-kernel-tools estimate_messages_tokens",
    }
    if not os.path.isdir(evals_dir):
        return pending
    result_files = sorted(
        os.path.join(evals_dir, f) for f in os.listdir(evals_dir) if f.endswith(".json")
    )
    if not result_files:
        return pending
    # Interface probe: once evals lands, aggregate `tasks[].usage` per task.
    # Until the schema exists we report what we found, never a derived number.
    pending["result_files_found"] = [os.path.basename(p) for p in result_files]
    return pending


def measure_idle(bin_path, seconds, period, base):
    """e. Idle overhead: one session left alone for `seconds`, sampled every
    `period`. CPU% is the delta of ps TIME over each interval (not ps's
    decaying %cpu); RSS is ps RSS. Median over the samples."""
    home, work = make_fresh(base)
    with PtySession([bin_path, "--no-update-check"], clean_env(home), work) as s:
        s.wait_for_paint(timeout=10.0)
        t0 = time.monotonic()
        cpu_intervals, rss_samples = [], []
        prev_cpu, prev_t = s.ps_line()[2], time.monotonic()
        while True:
            left = seconds - (time.monotonic() - t0)
            if left <= 0:
                break
            time.sleep(min(period, left))
            s.drain(0.1)  # keep the PTY buffer empty; no measurement role
            _, rss_kb, cpu_s = s.ps_line()
            now = time.monotonic()
            if now > prev_t:
                cpu_intervals.append((cpu_s - prev_cpu) / (now - prev_t) * 100.0)
            rss_samples.append(rss_kb / 1024.0)
            prev_cpu, prev_t = cpu_s, now
        return {
            "cpu_percent_median": round(statistics.median(cpu_intervals), 2) if cpu_intervals else None,
            "rss_mb_median": round(statistics.median(rss_samples), 1) if rss_samples else None,
            "samples": len(rss_samples),
            "window_seconds": seconds,
            "sample_period_seconds": period,
        }


# ---------------------------------------------------------------------------
# Footnotes + reporting.
# ---------------------------------------------------------------------------

def host_info():
    cpu, cores, mem_gb = platform.processor(), os.cpu_count(), None
    if sys.platform == "darwin":
        def _sysctl(key):
            return subprocess.run(["sysctl", "-n", key], capture_output=True,
                                  text=True, check=False).stdout.strip()
        cpu = _sysctl("machdep.cpu.brand_string") or cpu
        cores = int(_sysctl("hw.ncpu") or cores or 1)
        mem_bytes = int(_sysctl("hw.memsize") or 0)
        mem_gb = round(mem_bytes / (1024.0 ** 3), 1) if mem_bytes else None
        os_name = f"macOS {platform.mac_ver()[0]} (Darwin {platform.release()})"
    else:
        # ARM Linux has no "model name" line (it has "CPU part" instead), so
        # the x86 path alone leaves the host unnamed on aarch64. Fall back
        # through the fields that do exist, then to the machine arch.
        cpu_fields = ("model name", "Hardware", "cpu model", "Processor")
        try:
            with open("/proc/cpuinfo") as f:
                for line in f:
                    for field in cpu_fields:
                        if line.startswith(field + "\t") or line.startswith(field + ":"):
                            value = line.split(":", 1)[1].strip()
                            if value:
                                cpu = value
                                break
                    if cpu:
                        break
            with open("/proc/meminfo") as f:
                for line in f:
                    if line.startswith("MemTotal"):
                        mem_gb = round(int(line.split()[1]) / (1024.0 ** 2), 1)
                        break
        except OSError:
            pass
        if not cpu:
            cpu = f"{platform.machine()} (host CPU name unavailable)"
        os_name = f"{platform.system()} {platform.release()}"
    return {
        "os": os_name,
        "arch": platform.machine(),
        "cpu": cpu or "unknown",
        "cores": cores,
        "memory_gb": mem_gb,
        "cgroup_cpu_max": cgroup_cpu_max(),
        "cgroup_memory_max_gb": cgroup_memory_max_gb(),
    }


def cgroup_cpu_max() -> str | None:
    """The cgroup CPU quota, if this process is capped by one.

    `nproc` and `os.cpu_count()` report the host's CPUs; under a cgroup cap
    the process actually gets a fraction of them. Without this the footnote
    would claim 10 cores on a 1-core box.
    """
    for path in ("/sys/fs/cgroup/cpu.max", "/sys/fs/cgroup/cpu/cpu.cfs_quota_us"):
        try:
            with open(path) as f:
                raw = f.read().strip()
        except OSError:
            continue
        if path.endswith("cpu.max"):
            # "<quota> <period>" — quota "max" means uncapped.
            parts = raw.split()
            if len(parts) == 2 and parts[0] != "max":
                try:
                    return f"{int(parts[0]) / int(parts[1]):.2f}"
                except ValueError:
                    return None
        else:
            try:
                quota = int(raw)
            except ValueError:
                return None
            with open("/sys/fs/cgroup/cpu/cpu.cfs_period_us") as f:
                period = int(f.read().strip())
            return f"{quota / period:.2f}" if quota > 0 else None
    return None


def cgroup_memory_max_gb() -> float | None:
    """The cgroup memory ceiling, if this process is capped by one.

    /proc/meminfo inside a container reports the host's RAM, not the limit —
    a 1-GB-capped container on a 16-GB host would footnote "16 GB".
    """
    for path in ("/sys/fs/cgroup/memory.max", "/sys/fs/cgroup/memory/memory.limit_in_bytes"):
        try:
            with open(path) as f:
                raw = f.read().strip()
        except OSError:
            continue
        if raw == "max":
            return None
        try:
            limit = int(raw)
        except ValueError:
            continue
        # An unlimited cgroup shows a huge sentinel; treat it as "no cap".
        if limit >= (1 << 60):
            return None
        return round(limit / (1024.0 ** 3), 2)
    return None


def git_rev():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    try:
        rev = subprocess.run(["git", "rev-parse", "--short", "HEAD"],
                             capture_output=True, text=True, check=False,
                             cwd=root).stdout.strip()
        dirty = subprocess.run(["git", "status", "--porcelain"],
                               capture_output=True, text=True, check=False,
                               cwd=root).stdout.strip()
        return rev + ("-dirty" if dirty else "")
    except OSError:
        return "unknown"


def binary_identity(bin_path):
    ver = subprocess.run([bin_path, "--version"], capture_output=True,
                         text=True, check=False).stdout.strip()
    return {"path": bin_path, "version": ver.splitlines()[0] if ver else "unknown"}


def footnote_lines(meta):
    h = meta["host"]
    mem = f"{h['memory_gb']} GB RAM" if h["memory_gb"] else "RAM unknown"
    lines = [
        f"- Host: {h['cpu']} ({h['cores']} cores), {mem}, {h['os']} ({h['arch']})",
    ]
    # A cgroup cap is the number that actually matters — the host's cores and
    # RAM say nothing about what the process was allowed to use.
    caps = []
    if h.get("cgroup_cpu_max"):
        caps.append(f"{h['cgroup_cpu_max']} CPU")
    if h.get("cgroup_memory_max_gb") is not None:
        caps.append(f"{h['cgroup_memory_max_gb']} GB")
    if caps:
        lines.append(f"- cgroup limits: {' · '.join(caps)}")
    lines += [
        f"- Date: {meta['date_utc']} (UTC)",
        f"- Binary: {meta['binary']['path']} — {meta['binary']['version']}, "
        f"git {meta['git_rev']}, sha256 {meta['binary'].get('sha256', 'n/a')[:16]}…",
        f"- Method: {meta['method_note']}",
    ]
    return lines


def render_markdown(meta, metrics, env_overrides):
    b = metrics["binary_size"]
    cs = metrics["cold_start_ms"]
    mem = metrics["memory"]
    idle = metrics["idle"]
    tok = metrics["token_account"]
    tok_msg = "PENDING — " + tok["depends_on"]
    lines = [
        f"# phimint bench baseline — {meta['date_utc']}",
        "",
        "Reproduce: `bash bench/run.sh`"
        + (f" (with {env_overrides})" if env_overrides else ""),
        "",
        "| metric | value | method |",
        "|---|---|---|",
        f"| cold start to first frame | **{cs['median']} ms** | exec → first paint byte, "
        f"median of n={cs['n']} |",
        f"| first frame complete | {cs['frame_complete_median_ms']} ms | end of first paint burst, median |",
        f"| first session RSS | **{mem['first_session_rss_mb']} MB** | concurrent sessions, "
        f"median of {mem['trials']} trials |",
        f"| per additional session RSS | **+{mem['per_additional_session_rss_mb']} MB** | "
        f"(total K − first) / (K−1), K={mem['samples'][0]['sessions'] if mem['samples'] else '?'} |",
        f"| binary size | **{b['mb']} MB** (gzip {b['gzip_mb']} MB) | release binary, gzip as download-size proxy |",
        f"| same-task token account | {tok_msg} | interface reserved — see bench/README.md |",
        f"| idle CPU | {idle['cpu_percent_median']} % | 1 session, {idle['window_seconds']} s idle, "
        f"median of {idle['samples']} samples (ΔCPU/Δt) |",
        f"| idle RSS | {idle['rss_mb_median']} MB | same window, median RSS |",
        "",
        "## Footnotes",
        *footnote_lines(meta),
        "",
        "Caliber: phimint's absolute numbers only — no competitor names, no "
        "wall-clock rankings (bench/README.md).",
        "",
    ]
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser(description="phimint bench measurement core")
    ap.add_argument("--bin", required=True, help="phimint binary to measure")
    ap.add_argument("--out", default="bench/out", help="output directory")
    ap.add_argument("--label", default=None, help="output file label (default: UTC timestamp)")
    ap.add_argument("--cold-n", type=int, default=10)
    ap.add_argument("--mem-trials", type=int, default=3)
    ap.add_argument("--mem-sessions", type=int, default=3)
    ap.add_argument("--idle-seconds", type=int, default=300)
    ap.add_argument("--idle-sample-seconds", type=int, default=10)
    ap.add_argument("--evals-dir", default=None,
                    help="evals output dir for the token-account interface "
                         "(default: <repo>/evals/out)")
    args = ap.parse_args()

    bin_path = os.path.abspath(args.bin)
    if not os.path.isfile(bin_path):
        sys.exit(f"bench: binary not found: {bin_path}")
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    evals_dir = args.evals_dir or os.path.join(root, "evals", "out")
    label = args.label or time.strftime("%Y%m%d-%H%M%S", time.gmtime())
    os.makedirs(args.out, exist_ok=True)

    meta = {
        "schema": "phimint-bench/1",
        "date_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "git_rev": git_rev(),
        "host": host_info(),
        "binary": binary_identity(bin_path),
        "run": {
            "cold_n": args.cold_n,
            "mem_trials": args.mem_trials,
            "mem_sessions": args.mem_sessions,
            "idle_seconds": args.idle_seconds,
            "idle_sample_seconds": args.idle_sample_seconds,
        },
        "method_note": (
            "fresh HOME + dummy config per trial, `--no-update-check`, PTY 40x120 "
            "with DSR/OSC11 answered; medians throughout"
        ),
    }
    env_overrides = " ".join(
        f"{k}={v}" for k, v in [
            ("BENCH_COLD_N", args.cold_n), ("BENCH_MEM_TRIALS", args.mem_trials),
            ("BENCH_MEM_SESSIONS", args.mem_sessions),
            ("BENCH_IDLE_SECONDS", args.idle_seconds),
            ("BENCH_IDLE_SAMPLE_S", args.idle_sample_seconds),
        ] if v != ap.get_default(k.lower().replace("bench_", "").replace("_", "-"))
    )

    scratch = tempfile.mkdtemp(prefix="phimint-bench-")
    try:
        print(f"bench: measuring {bin_path}")
        print(f"bench: [a] cold start × {args.cold_n} …")
        cs = measure_cold_start(bin_path, args.cold_n, scratch)
        print(f"      → {cs['median']} ms median")
        print(f"bench: [b] memory × {args.mem_trials} trials of {args.mem_sessions} sessions …")
        mem = measure_memory(bin_path, args.mem_trials, args.mem_sessions, scratch)
        print(f"      → first {mem['first_session_rss_mb']} MB, "
              f"+{mem['per_additional_session_rss_mb']} MB per extra session")
        print("bench: [c] binary size …")
        size = measure_binary_size(bin_path)
        print(f"      → {size['mb']} MB (gzip {size['gzip_mb']} MB)")
        print("bench: [d] token account …")
        tok = token_account(evals_dir)
        print(f"      → {tok['status']}"
              + (f" ({tok['depends_on']})" if tok["status"] == "pending" else ""))
        print(f"bench: [e] idle × {args.idle_seconds}s (sample every "
              f"{args.idle_sample_seconds}s) …")
        idle = measure_idle(bin_path, args.idle_seconds, args.idle_sample_seconds, scratch)
        print(f"      → CPU {idle['cpu_percent_median']}%, RSS {idle['rss_mb_median']} MB")
    finally:
        shutil.rmtree(scratch, ignore_errors=True)

    meta["binary"]["sha256"] = size["sha256"]
    metrics = {
        "cold_start_ms": cs,
        "memory": mem,
        "binary_size": size,
        "token_account": tok,
        "idle": idle,
    }
    report = {"meta": meta, "metrics": metrics}

    json_path = os.path.join(args.out, f"{label}.json")
    md_path = os.path.join(args.out, f"{label}.md")
    with open(json_path, "w") as f:
        json.dump(report, f, indent=2, sort_keys=True)
        f.write("\n")
    md = render_markdown(meta, metrics, env_overrides)
    with open(md_path, "w") as f:
        f.write(md)
    # stable aliases so `bench/out/latest.*` is always the newest run
    for src, name in ((json_path, "latest.json"), (md_path, "latest.md")):
        shutil.copyfile(src, os.path.join(args.out, name))

    print(f"\nbench: wrote {md_path}")
    print(f"bench: wrote {json_path}")
    print()
    print(md)


if __name__ == "__main__":
    main()
