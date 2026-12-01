# phimint — measured

> The numbers behind the claims. Every figure here was measured on a real
> machine with the script named beside it; nothing is estimated.
>
> - **How to reproduce**: [`bench/README.md`](../bench/README.md) — the
>   measurement harness, the caliber rules, and the knobs.
> - **Chinese version**: [`BENCHMARK_CN.md`](https://gitee.com/chenkangzeng_admin/phimint/blob/main/docs/BENCHMARK_CN.md)
>   (mirrors) · [`AtomGit`](https://atomgit.com/hibuka-labs/phimint/blob/main/docs/BENCHMARK_CN.md)

## The one-line answer

**A 1-core / 1-GB server runs a full coding task with room to spare.**
Cold start to first frame: **16.2 ms**. One session resident: **25.4 MB**
(2.5% of the 1 GB). Five concurrent sessions peak at **240.7 MB**. Not one
OOM kill across the whole run.

---

## Two test beds — read the column, not just the number

These are **different machines and different binaries**. Quoting them side by
side without the label would look like a contradiction; it isn't.

| | Test bed A — the server | Test bed B — the laptop |
|---|---|---|
| What it answers | "can it run on a small server?" | "what does it cost on my machine?" |
| Host | native **linux/arm64** container | macOS arm64 (Apple Silicon) |
| Limits | **1 CPU / 1 GB** hard-capped by cgroup | none |
| Binary | official release artifact `phimint-0.15.0-linux-aarch64` (sha256 verified against `sha256sums.txt`) | local release build |
| Cold start | **16.2 ms** | **42.8 ms** |
| First session RSS | **25.4 MB** | **27.7 MB** |
| Each extra session | **+25.4 MB** | **+28.2 MB** |
| Binary size | **58.6 MB** (gzip 19.7 MB) | 75.5 MB (gzip 22.1 MB) |
| Idle overhead | **0.0 % CPU** · 25.4 MB | 0.81 % CPU · 27.8 MB |

Test bed A is the one that backs the "1 核 1G 服务器丝滑跑完整个编码任务"
promise. Test bed B is the one the README's "By the numbers" table quotes.

> **Why native arm64 matters.** An x86 container under emulation inflated cold
> start by 17× (279 ms vs 16.2 ms) — the number was measuring the emulator,
> not phimint. Production servers are native arm64 or x86; emulated numbers
> are worthless.

---

## Test bed A — 1 core, 1 GB

### Real coding tasks

Driven through a PTY against a live provider (`scripts/e2e_task.py`). Each row
is a task where the agent had to read code, change it, and prove the change.

| Task | Result | Wall time | Peak RSS |
|---|---|---|---|
| Python: fix a bug, verify | ✅ prints `5` | 6.7 s | 29.5 MB |
| Rust: fix a bug, `cargo run` | ✅ prints `5` | 9.6 s | 29.9 MB |
| Rust: add a function, `cargo run` | ✅ prints `11` | 17.3 s | 29.9 MB |
| 3 concurrent real tasks | ✅ 3/3 | 20.6 s | **305.2 MB** (cgroup peak) |
| 5 concurrent real tasks | ✅ 5/5 | 12.1 s | **240.7 MB** (cgroup peak) |

`memory.events` reported `oom 0 / oom_kill 0` for the entire run.

### What the agent actually did

Read straight out of the product's own `turn_*.jsonl` session log — not from a
script's expectations:

```
read_file → edit_file → execute_command
```

```
read_file → edit_file → execute_command(cargo run)
                     → execute_command(fix PATH)
                     → execute_command(cargo run) ✅
```

In the second chain the agent's first `cargo run` failed with
`cargo: not found`. It noticed that `~/.cargo/bin` was missing from PATH,
changed its own command, and got the right output. Nothing was fed to it.

### Concurrency

| Sessions | Result | cgroup peak | oom_kill |
|---|---|---|---|
| 8 | ✅ 8/8 | 198–527 MB | 0 |
| 12 | ✅ 12/12 × 5 rounds | ~250 MB | 0 |
| 14 | ✅ 14/14 × 3 rounds | — | 0 |
| 20 | ⚠️ 19/20 — **every file correct** | — | 0 |

The 20-session run hit **upstream rate limiting**, not a resource wall. The
session log says `Stream request failed, retrying {"status":429}` →
`LLM request timed out`. All 20 sessions edited their files correctly; only
the final "summarise" call was throttled. A hosted provider will throttle you
the same way — this is the **provider's capacity ceiling, not the server's**.

### The PTY smoke suite under the cap

The repository's terminal smoke suite — **15 scenarios, 101 assertions** —
had never run under a resource cap. It does:

| Environment | Result | Notes |
|---|---|---|
| Host (no cap) | 97/101 | 4 failures were from uncommitted working-tree changes |
| **1C1G container** | **96/101** | all 4 failures are `clipboard unavailable` (no X11 / pbcopy in the container) |

**The cap introduced no new failures.** The suite peaked at **186.9 MB of
1024 MB**, `oom_kill 0`.

> One trap worth naming: the suite defaults to `target/debug/phimint` (262 MB,
> a Mach-O file). That binary is macOS-only and cannot enter a Linux
> container — you must test the **release** build (58.6 MB), which is what real
> users actually install.

### Language servers in the same box

| Process | RSS |
|---|---|
| `rust-analyzer` alone | 45.4 MB |
| phimint, one session | 25.4–29.9 MB |
| Both together (cgroup total) | 242 MB / 1024 MB |

---

## Appendix — 0.5 core, 512 MB

Same method, one notch down: `--cpus 0.5 --memory 512m --memory-swap 512m`,
native arm64. Limits confirmed via cgroup (`cpu.max = 50000 100000`,
`memory.max = 536870912`).

| Metric | 1C1G | **0.5C / 512M** | Change |
|---|---|---|---|
| Cold start | 16.2 ms | **22.3 ms** | +38% |
| First session RSS | 25.4 MB | **25.7 MB** | flat |
| Idle CPU | 0.0 % | **0.0 %** | flat |

Real tasks all passed (Python fix 8.2 s, Rust fix + `cargo run` 7.7 s, a
`cargo build` compiled in 1.1 s). Concurrency is where it gets tight:

| Concurrent sessions | Result | cgroup peak | oom_kill |
|---|---|---|---|
| 5 | ✅ 5/5 | 306.6 MB / 512 MB | 0 |
| 20 | ✅ all correct | 474.3 MB / 512 MB | 0 |
| 25 | ⚠️ some killed | 512.2 MB (capped) | 5 |
| 30 | ⚠️ | 512.0 MB (capped) | 12 |
| 40 | ❌ `Killed` | — | 13 |

**Read this as a ceiling, not a recommendation.** 512 MB runs phimint fine for
a single session — 25 MB of 512 MB is enormous headroom. But the safety line
is about **20 concurrent sessions**; past that the box is OOM-killed. One
rust-analyzer plus one `cargo build` plus a few sessions will get you close.

Half a core barely registers: phimint spends its life waiting on the model
(I/O-bound), so the CPU quota is not the constraint.

---

## Reproducing the 1C1G numbers

```bash
# 1. A native arm64 box with a hard 1-CPU / 1-GB cap
docker run -d --name phimint1g --platform linux/arm64 \
  --cpus 1 --memory 1g --memory-swap 1g \
  debian:bookworm-slim sleep infinity

# 2. Install the artifact (use a China mirror — GitHub downloads truncate)
docker cp phimint phimint1g:/usr/local/bin/phimint
docker exec phimint1g sh -c 'apt-get update -qq && apt-get install -y python3 procps'

# 3. Point it at a provider
docker exec phimint1g mkdir -p /root/.phimint
docker exec phimint1g sh -c 'cat > /root/.phimint/config.json' <<EOF
{ "base_url": "<your endpoint>", "protocol": "anthropic",
  "api_key": "<key>", "main": "<model>", "lite": "<model>" }
EOF

# 4. Run a real task
docker cp scripts/e2e_task.py phimint1g:/tmp/
docker exec phimint1g python3 /tmp/e2e_task.py \
  --bin /usr/local/bin/phimint --workspace /work --home /root \
  --expect-tools read_file,edit_file,execute_command \
  --expect-cmd "python3 -c 'from m import f; print(f(2,3))'" --expect-out 5 \
  --prompt "把 m.py 里的减法改成加法，然后验证。"

# 5. Watch the memory ceiling while it runs
docker exec phimint1g sh -c 'cat /sys/fs/cgroup/memory.events'
```

`scripts/pty_smoke/peak_cgroup.py` wraps any command and reports the cgroup
memory peak plus the oom-event delta — the smoke suite cannot answer "how
close to the wall was that?" about itself.

---

## Method notes

- **Medians throughout.** Cold start n=10; memory 3 trials × 3 sessions;
  idle 3 samples over the window.
- **Fresh state per trial.** New HOME and a dummy config each run, with
  `--no-update-check` so no network variance leaks into the timing.
- **The TUI needs a terminal handshake.** It queries the cursor position
  (`ESC [ 6 n`) before painting, so the harness embeds a minimal terminal
  emulator that answers that query and the OSC 11 background probe the way a
  real terminal does.
- **Footnotes travel with every number.** Host CPU / cores / RAM / OS / arch,
  UTC date, per-metric N, binary path + version + git revision + sha256.
- **Caliber.** phimint's absolute numbers only. No competitor names, no
  wall-clock ranking tables — agent behaviour differs per task, so raw speed
  says nothing about quality. See `bench/README.md` for the full rules.

## Known limits of these numbers

- The container cap is a **proxy** for a small server, not a server: no real
  disk I/O, no other tenants, no noisy-neighbour effects.
- The provider was reached over the host's network. Latency and rate limits
  are the provider's, not the box's.
- Binary sizes differ between test beds because they are different builds
  (zigbuild release vs. a local release build) — compare within a column, not
  across rows.