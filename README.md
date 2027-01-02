# phimint

**English** · [中文](https://gitee.com/chenkangzeng_admin/phimint)

**Pronounced** `/ˈfaɪmɪnt/` ("fie-mint", phi + mint).

<p align="center"><img src="docs/assets/og-image.png" alt="phimint — an open-source AI coding agent that lives in your terminal" width="460"></p>

**A terminal AI coding agent written in Rust.**

phimint is a single-binary agent for code work: it reads and edits files, runs
commands, and checks LSP diagnostics after edits. No Node.js runtime is needed;
Python is optional for code cells / CodeAct.

Built on [phi-agent](https://docs.phiagent.dev/) — the agent runtime ships as its own framework; phimint keeps only the terminal layer.

[![CI](https://github.com/hibuka-labs/phimint/actions/workflows/ci.yml/badge.svg)](https://github.com/hibuka-labs/phimint/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/phimint)](https://crates.io/crates/phimint)
[![npm](https://img.shields.io/npm/v/phimint)](https://www.npmjs.com/package/phimint)
[![docs.rs](https://docs.rs/phimint/badge.svg)](https://docs.rs/phimint)
[![coverage](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/hibuka-labs/phimint/main/bench/out/coverage/shields.json)](https://github.com/hibuka-labs/phimint/blob/main/bench/out/coverage/shields.json)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

[![platform](https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey)](https://github.com/hibuka-labs/phimint/releases)
[![GitHub downloads](https://img.shields.io/github/downloads/hibuka-labs/phimint/total)](https://github.com/hibuka-labs/phimint/releases)
[![GitHub stars](https://img.shields.io/github/stars/hibuka-labs/phimint)](https://github.com/hibuka-labs/phimint/stargazers)
[![Feishu group](https://img.shields.io/badge/Feishu%20group-join-blue)](https://applink.feishu.cn/client/chat/chatter/add_by_link?link_token=950nb604-f4e8-41cf-a2d5-c0498bfd9b73&qr_code=true)

<a href="https://github.com/hibuka-labs/phimint/releases/download/readme-assets/phimint-demo-30s.mp4"><img src="https://github.com/hibuka-labs/phimint/releases/download/readme-assets/phimint-demo-30s.webp" alt="phimint demo — a real 30-second session at 1x speed: install, ask, learn what broke, auto-fix, tests green"></a>

<sub>Demo · 30 s · **1x speed** (real session; cuts only skip waiting) —
<a href="https://github.com/hibuka-labs/phimint/releases/download/readme-assets/phimint-demo-30s.mp4">watch the mp4</a> ·
<a href="https://github.com/hibuka-labs/phimint/releases/download/readme-assets/phimint-lsp-loop.mp4">the edit → what broke → auto-fix loop</a></sub>

**Install** — one line, no Rust required:

```bash
curl -fsSL https://get.phimint.hibuka.com/install.sh | bash
```

Windows (PowerShell): `irm https://get.phimint.hibuka.com/install.ps1 | iex`

Uninstall: `phimint uninstall` — removes the binary and `~/.phimint/` in one command.

> [!NOTE]
> **What's new in v0.19.0** — the system prompt ships in two styles
> (`principle` / `balanced`), and the advanced-model list routes the
> principle one by tier instead of by vendor; three batch switches
> (`--no-ask-user` / `--red-test-guard` / `--throttle`) let an unattended
> run keep the closing discipline; `RepoMap` is a resident tool again, and
> a `face-default-noask` profile drops the AskUser picker. Full notes:
> [CHANGELOG.md](CHANGELOG.md).

## By the numbers

`bash bench/run.sh` reproduces every number below; method: [bench/README.md](bench/README.md).

| | Desktop |
|---|---|
| Cold start to first frame | **42.8 ms** |
| First session memory | **27.7 MB** |
| Each extra session | **+28.2 MB** |
| Binary size | **75.5 MB** — 22.1 MB downloaded |
| Idle overhead | **0.81 % CPU · 27.8 MB** |

And in a 1-core / 1-GB container:

| | 1 core / 1 GB |
|---|---|
| Cold start to first frame | **16.2 ms** |
| First session memory | **25.4 MB** — 2.5 % of 1 GB |
| 5 concurrent real coding tasks | **240.7 MB peak · 0 OOM kills** |

*Two test beds, so read the column: the desktop row was measured 2026-11-29 on
Apple M5 (10 cores), 32 GB RAM, macOS (arm64), running phimint 0.15.0; the
server row was measured 2026-11-30 inside a native arm64 container hard-capped
at 1 CPU / 1 GB, running the official 0.15.0 release artifact. Medians
throughout: cold start n=10, memory 3 trials, idle 3 samples; fresh config per
run, `--no-update-check`. Different machines and different binaries — compare
within a column. Method, full results and how to reproduce:*
*[docs/BENCHMARK.md](docs/BENCHMARK.md)*.

## Claw-SWE-Bench self-run

phimint 0.19.0 with **DeepSeek-V4.1-Flash-1214** (official DeepSeek endpoint)
resolved a mean of **293.3 / 350 (83.8%)** over three full self-run rounds of
[Claw-SWE-Bench](https://github.com/TokenRhythm/claw-swe-bench) — 350 tasks:
300 multilingual + 50 verified — at **US$7.26 per round** (about US$0.025 per
resolved task). Self-reported, bound to that model snapshot, and scored with
two documented judge corrections: a point measurement, not a cross-harness
comparison. Reproduction package (configs, per-round patches, scoring audit):
[hibuka-labs/phimint-benchmark](https://github.com/hibuka-labs/phimint-benchmark);
the same model snapshot evaluated on Hermes Agent is published separately:
[hibuka-labs/hermes-benchmark](https://github.com/hibuka-labs/hermes-benchmark).

## Features

- **Single Rust binary** — one executable, no Node.js runtime; one-line install,
  built-in update and uninstall. Python is optional for `Cell`/CodeAct.
- **Fast edit loop** — after an edit, LSP diagnostics point to file, line and
  column; the agent checks them, fixes issues and reruns tests without waiting
  for a full rebuild.
- **Context on demand** — repo map and ripgrep pull in only what the task needs;
  long sessions survive context rotation and can resume from disk.
- **Tools and extensions** — `Read` / `Edit` / `Shell` / `Cell`, parallel
  sub-agents, and plugins in three forms: wasm packs (in-process, typed WIT +
  Component Model call gate), user scripts, and MCP servers (out-of-process).
  One manifest, namespace and approval ledger covers all three.
- **Explicit control** — `auto` / `ask` / `deny` approval modes, model tiers
  (`main` / `lite` / `advanced`), and secrets stored as `${ENV:VAR}` references.

More detail: [user manual](docs/USAGE.md), [architecture](docs/ARCHITECTURE.md),
[benchmarks](docs/BENCHMARK.md), [the phi stack](#the-phi-stack).

phimint is an early-stage open-source project; interfaces and defaults may change.
Feedback and issue reports are welcome.

## Quick start

Three steps to a running agent: install a prebuilt binary (**no Rust required**),
add an API key, run.

### 1. Install

Prebuilt binaries ship with every release (macOS / Linux / Windows, arm64 + x64).
One-liner:

```bash
curl -fsSL https://get.phimint.hibuka.com/install.sh | bash
```

Windows (PowerShell):

```powershell
irm https://get.phimint.hibuka.com/install.ps1 | iex
```

The installer does the whole job: binary into `~/.local/bin` (PATH handled for
you), download checksum verified, `~/.phimint/config.json` written — all that's
left is the `api_key` line. `PHIMINT_NO_PATH_EDIT=1` keeps `PATH` yours;
`PHIMINT_INSTALL_DIR=<dir>` picks the install directory.

Or use a package manager:

```bash
brew install hibuka-labs/phimint/phimint   # macOS / Linux (Homebrew)
npm install -g phimint                   # also: pnpm add -g phimint / yarn global add phimint
cargo install phimint                    # from crates.io
```

On Windows, [Scoop](https://scoop.sh) is available:

```powershell
scoop bucket add hibuka-labs https://github.com/hibuka-labs/scoop-bucket
scoop install phimint                    # Scoop
```

The Windows Package Manager manifest is ready and under review upstream
([PR #520906](https://github.com/microsoft/winget-pkgs/pull/520906), version
0.20.2 — the only open submission for this package); `winget install
hibuka-labs.phimint` does not resolve yet. Use Scoop in the meantime.

Upgrade: `phimint update` for one-liner installs, or `brew upgrade phimint` /
`npm install -g phimint@latest` / `cargo install phimint --force` /
`scoop update phimint` — matching how you installed.

`phimint update` verifies the artifact's SHA-256 *and* its minisign signature
against the release key embedded in the binary — a checksum that arrives in
the same manifest proves nothing about who published it. A missing or wrong
signature stops the update and leaves your binary alone.

Uninstall: `phimint uninstall` — removes the binary and `~/.phimint/` (config
including the API key, sessions, history), plus the PATH entry the installer
added. `--keep-data` keeps the data; `--yes` skips the prompt.

### Supported platforms

| Platform | Minimum | Prebuilt artifacts |
|---|---|---|
| Linux | glibc 2.28 (Ubuntu 20.04, Debian 11, Rocky/Alma 8, Fedora 33+) | `x86_64`, `aarch64` |
| Windows | Windows 10 1809+ (installer needs PowerShell 5.1+) | `x86_64` |
| macOS | 12+ | Apple Silicon, Intel |

Linux binaries link against glibc 2.28 so they start on older distros; CI
builds and tests on Linux, Windows and macOS. Source installs
(`cargo install`) follow your own toolchain instead.

### 2. Configure

A one-minute step: you need an API key for any supported model provider
(OpenAI / Anthropic / DeepSeek / Aliyun / Moonshot / Gemini / Ollama …), or for
any OpenAI-compatible endpoint — OpenRouter, a local gateway, a company proxy.

The installer already wrote `~/.phimint/config.json` — open it and fill in the
`api_key` line. Installed another way? `phimint init` writes the same file, or
`phimint config set api_key sk-xxx` does it for you. `phimint config show`
prints what phimint resolved, with the key masked.

With no usable key — not in the file, not in `--api-key`, not in
`PHIMINT_API_KEY` — phimint stops before the first turn and names the file to
edit; it never starts a conversation it cannot pay for. If the endpoint turns
the key down later (401/403), one notice in the transcript names the file, the
masked key and the endpoint, so a dead key is a one-line fix instead of a
silent failure.

The file is JSON5 — comments and trailing commas welcome:

```json
{
  "base_url": "https://api.openai.com/v1",
  "api_key": "sk-xxx",
  "main": "gpt-5.4-mini",
  "lite": "gpt-4o-mini",
  "advanced": "o1-preview"
}
```

Different provider per tier — each tier can be an object with its own `model` /
`base_url` / `api_key`:

```json
{
  "main":     { "model": "gpt-5.4-mini", "base_url": "https://api.openai.com/v1", "api_key": "sk-openai" },
  "lite":     { "model": "deepseek-chat", "base_url": "https://api.deepseek.com/v1", "api_key": "sk-deepseek" },
  "advanced": { "model": "claude-opus-4", "base_url": "https://api.anthropic.com", "api_key": "sk-ant" }
}
```

Three tiers, three jobs: `main` is the chat session you talk to, `lite` is the
cheap lane (sub-agents and the completion judge default to it), `advanced` is
the strong lane for the work that deserves it. An unconfigured tier follows
`main`, so a one-model setup keeps working. `/lite <name>` and
`/advanced <name>` retarget a tier; `/models` lists what is configured.

`/model` switches the conversation's model and remembers it: the pick lands as
a top-level `model` selection pointer that overrides `main` without rewriting
the tier definitions, and it survives a restart until cleared. Bare `/model`
opens a picker (with a *Clear selection* row); a cleared selection falls back
to the configured `main`.

Or pass everything on the command line (see `config.json.example` for the full schema):

```bash
phimint --model gpt-5.4-mini --base-url https://api.openai.com/v1 --api-key sk-xxx
```

`config.json` also carries optional sections: `update` (update channels and
manifest endpoints for automated update checks), `ui.popup` (the `@`/`/`
popup band's layout and dimensions) and `ui.osc52` (the copy fallback for
machines with no local clipboard — headless boxes and SSH sessions).

Copying normally goes to your machine's clipboard. On a box that has none
(a headless server, an SSH session), phimint falls back to the terminal's
own clipboard over OSC 52, and the status bar says so
(`copied 42 chars (terminal clipboard)`). Set `ui.osc52` to `"off"` if your
terminal mangles OSC 52, or `"on"` to always use the terminal's clipboard.

### 3. Run

```bash
cd your-project && phimint
```

Type a task at the composer — e.g. `add a cached get_user function to the lib` —
and watch it read the code, edit, compile, and test until green. Keys, approval
modes, and a full walkthrough live in the [user manual](docs/USAGE.md).

## Quick reference

| Key | Action |
|---|---|
| `Enter` | send |
| `Ctrl+J` | newline in the composer |
| `Shift+Tab` | toggle the approval mode (`auto` ⇄ `ask`) |
| `Up` / `Down` | recall sent inputs |
| `Ctrl+C` | copy selection → cancel the run → clear the draft → quit |
| `Ctrl+V` | paste a screenshot |
| `Esc` | clear the selection, else the composer |

Approval modes: `auto` (everything allowed) · `ask` (confirm each write) ·
`deny` (read-only). Sub-agents inherit the mode of the main agent.

Common commands: `phimint update` · `phimint uninstall` · `phimint init` ·
`phimint config show` · `phimint --resume`.

`phimint doctor` diagnoses the configured endpoint without starting the TUI:
three progressive rings (offline → catalog → a chat probe behind `--full`),
each naming its breakpoint when it fails (DNS / TLS / 401 / 404 / 429 quota /
timeout). It exits non-zero when a ring fails, so it works as a CI gate.

Unattended runs use `--headless`: one turn without the TUI, the result JSON,
exit — the path benchmarks, CI and scripted agents take:

```bash
phimint --headless --prompt-file task.md --output-json result.json --timeout 1800
```

`--prompt-file -` reads the task from stdin, `--max-turns` caps the turn count,
and an expired `--timeout` reports `finish_reason: timeout`. `--approval ask`
is refused — nobody is at the terminal to answer — so use `auto` or `deny`.

Shell completions (bash / zsh / fish / elvish / powershell) come from the same
command tree the binary parses, so they never drift from the real CLI:

```bash
source <(phimint completion zsh)   # zsh
phimint completion bash > ~/.local/share/bash-completion/completions/phimint
```

Full key map, every flag, the tool surface, session files and internals:
**[docs/USAGE.md](docs/USAGE.md)**. The Chinese manual ships with the China mirrors.

How phimint is put together — layers, crate boundaries, the request data flow:
**[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)** (Chinese). Real usage cases:
**[docs/CASES.md](docs/CASES.md)** (Chinese).

The numbers behind the claims, and how to reproduce them:
**[docs/BENCHMARK.md](docs/BENCHMARK.md)** — cold start, memory, concurrency and
the 1-core/1-GB run, with the test beds each figure came from.

## The phi stack

Want to build your own agent? phimint is the terminal shell; the layers under it
are released as their own crates:

- **[phi-agent](https://docs.phiagent.dev/)** — the agent runtime: sessions,
  streaming, the tools facade. phimint is a shell on top of it.
- **phi-sdk** — a kit for building your own agent on the same foundation
  *(link goes live when it ships)*.
  <!-- TODO(H5): swap in the phi-sdk link once the repo is public — no dead link on purpose -->

## Versioning

phimint is on **0.x**: every released version installs, runs, and self-updates, but the **public API is not
guaranteed to be backward compatible**. If you use it as a library, pin the exact version
(`phimint = "=0.19.0"`); API stability is promised from 1.0 onwards.

Details: [docs/versioning-policy.md](docs/versioning-policy.md).

## License

MIT OR Apache-2.0 — see [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

Distribution binaries include the code-cell engine (`codexec`, `codexec-js`),
which is licensed under BUSL-1.1. The distribution binary as a whole is
licensed under MIT OR Apache-2.0, including those components as embedded in
the binary; the engine's source remains under its own license — see the
`codexec` and `codexec-js` repositories. Commercial licensing:
phimint@hibuka.com.

## Contact

GitHub Issues — [hibuka-labs/phimint](https://github.com/hibuka-labs/phimint/issues) ·
[Discussions](https://github.com/hibuka-labs/phimint/discussions)

Project page: [hibuka-labs.github.io/phimint](https://hibuka-labs.github.io/phimint/) —
English / [中文](https://hibuka-labs.github.io/phimint/zh/). China mirror (Chinese README
and manual): [Gitee](https://gitee.com/chenkangzeng_admin/phimint).

If you find phimint useful, a ⭐ helps others discover it.
