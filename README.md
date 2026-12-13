# phimint

**English** · [中文](https://atomgit.com/hibuka-labs/phimint)

**Pronounced** `/ˈfaɪmɪnt/` ("fie-mint", phi + mint).

<p align="center"><img src="docs/assets/og-image.png" alt="phimint — an open-source AI coding agent that lives in your terminal" width="460"></p>

**A terminal AI coding agent written in Rust — one binary to download, and 1 core with 1 GB of RAM runs a full coding task.**

No Node.js. Python is optional — it gives the code road its full engine; without it the road falls back to an embedded JavaScript sandbox, and phimint runs fine either way.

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
[![AtomGit stars](https://atomgit.com/hibuka-labs/phimint/star/new_badge.svg)](https://atomgit.com/hibuka-labs/phimint)
[![Feishu group](https://img.shields.io/badge/Feishu%20group-join-blue)](https://applink.feishu.cn/client/chat/chatter/add_by_link?link_token=2f0u8290-e767-40bb-b37c-5eae9efeea10)

<a href="https://github.com/hibuka-labs/phimint/releases/download/readme-assets/phimint-demo-30s.mp4"><img src="https://github.com/hibuka-labs/phimint/releases/download/readme-assets/phimint-demo-30s.webp" alt="phimint demo — a real 30-second session at 1x speed: install, ask, learn what broke, auto-fix, tests green"></a>

<sub>Demo · 30 s · **1x speed** (real session; cuts only skip waiting) —
<a href="https://github.com/hibuka-labs/phimint/releases/download/readme-assets/phimint-demo-30s.mp4">watch the mp4</a> ·
<a href="https://github.com/hibuka-labs/phimint/releases/download/readme-assets/phimint-lsp-loop.mp4">the edit → what broke → auto-fix loop</a></sub>

**Install** — one line, no Rust required:

```bash
curl -fsSL https://github.com/hibuka-labs/phimint/releases/latest/download/install.sh | bash
```

Windows (PowerShell): `irm https://github.com/hibuka-labs/phimint/releases/latest/download/install.ps1 | iex`

Uninstall: `phimint uninstall` — removes the binary and `~/.phimint/` in one command.

> [!NOTE]
> **What's new in v0.16.0** — `phimint doctor` gives the provider probe a verdict a
> CI can gate (exit code, not a vibe); a model **fallback chain** takes over when the
> lane breaks, and the hop is accounted per session; `/model` grows **endpoint
> presets**; `phimint completion <shell>` gives the shell completion for the CLI it
> parses; copying works over SSH with no clipboard daemon. Full notes:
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

And on the small server the README's first line promises:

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

## Features

*Fix it and know what broke → long runs don't go to waste → nothing happens without a
stated reason — a terminal teammate you can hand the keys to.*

### A fast inner loop

- **You know what broke** — right after an edit the breakage comes back as a list:
  file, line, what broke. The agent checks it, fixes it, and runs the tests on its own.
- **Context on demand** — a map of the repo and fast search pull in what the task needs
  instead of stuffing the whole repo into the window.

### Light by nature

- **One binary, nothing to install** — a single self-contained Rust executable.
  SSH onto a bare 1-core 1-GB server, one `curl` line, and you're in a full
  coding session.

### Long runs don't go to waste

- **Long runs don't go to waste** — forty minutes in, the result still lands on your
  desk: sessions are on disk while they run, so a closed terminal is a
  `phimint --resume`, not a restart — and work that finished while you were away
  reports back on its own.
- **Parallel sub-agents** — several investigations at once: read-only by default,
  write access granted per launch; each pushes its report back and the task panel
  tracks them live.
- **CodeAct — optional, Python preferred** — bulk renames and data wrangling ride
  one script instead of a long chain of single-purpose calls, in a session where
  last call's variables are still around and intermediate data stays local. The
  round-trips you don't make are the tokens you don't spend. Python 3 is the
  preferred engine. With no Python on the machine, the tool road falls back to
  an embedded QuickJS sandbox: same resident-session idea, narrower surface — no
  filesystem, no network, no third-party libraries, so file work and network
  fetches go through `sh.run`. (The CodeAct action road itself still needs
  Python; without it that road resolves to the tool road.)

### Nothing goes off-script

- **It says what it's about to do** — before each move, the plan; with each change, a
  one-line reason — the transcript reads like a teammate working in the open.
- **Everything is your call** — approval modes `auto` / `ask` / `deny` (sub-agents
  inherit them); secrets reach disk as `${ENV:VAR}` references and never as values.
- **The agent never decides for you** — layout and option trade-offs land side by side
  on a browser canvas and your click comes back as a real turn; quick questions use a
  terminal picker (2–4 options). The desktop agent can look at your screen and move
  the pointer, and asks before it changes anything.

### Grows with you

- **Everything is a plugin** — MCP servers, user scripts and wasm packs all plug in
  behind one contract, so adding capability doesn't mean touching the core. `/tools`
  lists every tool's source and switches any of them off.
- **Model tiers that match the budget** — `main` for the conversation, `lite` for
  sub-agents and summaries, `advanced` for the hard problems; cheap work doesn't burn
  the expensive model.
- **The groundwork already ships** — want to build your own agent? phimint is a shell
  over a family of crates, each released on its own — see [The phi stack](#the-phi-stack).

## Quick start

Three steps to a running agent: install a prebuilt binary (**no Rust required**),
add an API key, run.

### 1. Install

Prebuilt binaries ship with every release (macOS / Linux / Windows, arm64 + x64).
One-liner:

```bash
curl -fsSL https://github.com/hibuka-labs/phimint/releases/latest/download/install.sh | bash
```

Windows (PowerShell):

```powershell
irm https://github.com/hibuka-labs/phimint/releases/latest/download/install.ps1 | iex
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

Also on Windows, [winget](https://learn.microsoft.com/windows/package-manager/winget/)
(the Windows Package Manager, built into Windows 11 and recent Windows 10):

```powershell
winget install hibuka-labs.phimint       # winget
```

Upgrade: `phimint update` for one-liner installs, or `brew upgrade phimint` /
`npm install -g phimint@latest` / `cargo install phimint --force` /
`scoop update phimint` / `winget upgrade hibuka-labs.phimint` — matching how
you installed.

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
(OpenAI / Anthropic / DeepSeek / Aliyun / Moonshot / Gemini / Ollama …).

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

Want to build your own agent? The groundwork already ships. phimint is the
terminal shell; the layers under it are released as their own crates:

- **[phi-agent](https://docs.phiagent.dev/)** — the agent runtime: sessions,
  streaming, the tools facade. phimint is a shell on top of it.
- **phi-sdk** — a kit for building your own agent on the same foundation
  *(link goes live when it ships)*.
  <!-- TODO(H5): swap in the phi-sdk link once the repo is public — no dead link on purpose -->

## Versioning

phimint is on **0.x**: every released version installs, runs, and self-updates, but the **public API is not
guaranteed to be backward compatible**. If you use it as a library, pin the exact version
(`phimint = "=0.16.0"`); API stability is promised from 1.0 onwards.

Details: [docs/versioning-policy.md](docs/versioning-policy.md).

## License

MIT OR Apache-2.0 — see [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

## Contact

GitHub Issues — [hibuka-labs/phimint](https://github.com/hibuka-labs/phimint/issues) ·
[Discussions](https://github.com/hibuka-labs/phimint/discussions)

Project page: [hibuka-labs.github.io/phimint](https://hibuka-labs.github.io/phimint/) —
English / [中文](https://hibuka-labs.github.io/phimint/zh/). China mirrors (Chinese README
and manual): [Gitee](https://gitee.com/chenkangzeng_admin/phimint) ·
[AtomGit](https://atomgit.com/hibuka-labs/phimint).

If you find phimint useful, a ⭐ helps others discover it.
