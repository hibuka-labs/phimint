#!/usr/bin/env python3
"""Sample the cgroup memory peak while the smoke suite runs.

The smoke suite spawns the TUI many times; this wrapper samples
/sys/fs/cgroup/memory.current around the run and reports the peak plus any
OOM events. That answers the question the suite itself cannot: on a 1-GB box,
how close to the wall does the suite actually get?
"""
import os
import subprocess
import sys
import threading
import time

CG = "/sys/fs/cgroup/memory.current"
EVENTS = "/sys/fs/cgroup/memory.events"


def read_int(path):
    try:
        with open(path) as f:
            return int(f.read().strip())
    except OSError:
        return 0


def main():
    peak = 0
    stop = threading.Event()

    def sampler():
        nonlocal peak
        while not stop.is_set():
            peak = max(peak, read_int(CG))
            time.sleep(0.05)

    t = threading.Thread(target=sampler, daemon=True)
    t.start()
    before = dict(l.split(": ") for l in open(EVENTS) if ": " in l)
    t0 = time.monotonic()
    rc = subprocess.call(sys.argv[1:])
    stop.set()
    t.join(timeout=2)
    after = dict(l.split(": ") for l in open(EVENTS) if ": " in l)
    oom_delta = int(after.get("oom_kill", 0)) - int(before.get("oom_kill", 0))
    print(f"\n=== cgroup memory ===")
    print(f"peak:        {peak / 1024 / 1024:.1f} MB of "
          f"{read_int('/sys/fs/cgroup/memory.max') / 1024 / 1024:.0f} MB")
    print(f"oom_kill:    {oom_delta} (was {before.get('oom_kill', '0').strip()})")
    print(f"oom:         {after.get('oom', '0').strip()}")
    print(f"elapsed:     {time.monotonic() - t0:.1f}s")
    print(f"suite exit:  {rc}")
    return rc


if __name__ == "__main__":
    sys.exit(main())