# bench/ — measurement infrastructure

One-command, re-runnable numbers for the README's "let the numbers speak"
line (H-b) and the coverage badge's data source (A-arch §3.3).

```bash
bash bench/run.sh          # bench baseline: cold start / memory / size / idle
bash bench/coverage.sh     # line coverage → shields endpoint JSON
```

## Caliber (口径) — the three-layer rule

Decided 2026-11-27 (H-readme-landing.md §3.2). It is the whole point of this
directory, so it lives at the top:

1. **README publishes phimint's absolute numbers only** — cold start X ms,
   first session Y MB, +Z MB per additional session, size W MB. Never a
   competitor's name, never a ranking table.
2. **Comparison data goes to the internal ledger only** — `BENCH_COMPARE_BIN`
   runs the same suite against a second binary into `bench/out/internal/`
   (generated, never committed). It informs product decisions; it is never
   copied into README or any public page.
3. **If a comparison is ever published**: anonymized "Tool A/B/C" + open
   repro scripts, in an independent blog post — never the main README.

Also fixed by the same decision: **no wall-clock rankings**. Agent behavior
differs per task, so raw speed says nothing about quality; task comparisons
speak through assertion pass rates (the evals work), not milliseconds.

## Metrics

| # | metric | method |
|---|---|---|
| a | cold start to first frame | exec → first paint byte on a PTY; median of N=10. Fresh HOME + dummy config per run, `--no-update-check` (no network variance). Frame-complete time (end of first paint burst) is recorded as a secondary reading |
| b | RSS: first session + per additional session | K=3 **concurrent** phimint processes sharing one fresh config home; first = RSS of the first process, marginal = (total K − first)/(K−1); median of 3 trials |
| c | binary size | release binary bytes; gzip size as the download-size proxy |
| d | same-task token account | **interface reserved, no numbers yet** — depends on the A-arch evals task set (10 tasks, A-arch-quality.md §3.2). When it lands, this aggregates per-task *measured* usage (session usage ledger). It will never estimate: token estimation has a single source (phi-kernel-tools' `estimate_messages_tokens`) and a second formula would drift |
| e | idle overhead | 1 session idle 5 min, sampled every 10 s; CPU% = ΔCPU/Δt per interval, RSS = ps RSS; medians |

The first-frame measurement needs a real terminal handshake: the TUI queries
the cursor position (`ESC [ 6 n`) before painting, so the harness embeds a
minimal terminal emulator that answers that query (and the OSC 11 background
probe) the way a real terminal does.

## Reproduction (复现三件套)

1. **Scripts in-repo**: everything here, one command each.
2. **Every output carries a footnote**: host CPU / cores / RAM / OS / arch,
   UTC date, per-metric N, binary path + version + git rev + sha256. Any
   number in any table can be traced to the machine and run that made it.
3. **Caliber stated**: this file + the script headers; the report footer
   repeats the one-line rule.

Variables are controlled as the design requires: same machine (footnoted),
fresh config per trial, medians throughout. `bench/out/<stamp>.{md,json}` +
`bench/out/latest.{md,json}`; re-running produces the same structure
(timestamps and values change, keys and table rows do not).

Tuning knobs (see `bench/run.sh` header): `BENCH_COLD_N`, `BENCH_MEM_TRIALS`,
`BENCH_MEM_SESSIONS`, `BENCH_IDLE_SECONDS`, `BENCH_IDLE_SAMPLE_S`,
`PHIMINT_BIN`, `BENCH_BUILD=1`. Quick smoke: `BENCH_IDLE_SECONDS=30 bash
bench/run.sh`.

## Internal comparison (reserved slot)

```bash
BENCH_COMPARE_BIN=/path/to/other-tool bash bench/run.sh
# → bench/out/internal/compare-…  (internal ledger — never README material)
```

## Coverage (A-arch §3.3)

`bash bench/coverage.sh` — line coverage over the whole crate measured by
plain `cargo test` (default features, same caliber as the gates). Output:

- `bench/out/coverage/summary.txt` — human table (per-file + TOTAL)
- `bench/out/coverage/coverage.json` — machine summary + lowest-coverage
  files (the priority worklist for test reinforcement)
- `bench/out/coverage/shields.json` — shields.io **endpoint** payload; the
  README badge is self-reported from this file (no codecov — third-party
  reachability from mainland China is unverified)

Coverage **reports, it never gates**: no `--fail-under`, no ratchet. CI's
coverage job is green as long as the tooling runs (the number is data).
