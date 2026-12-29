# Changelog

All notable changes to phimint.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.20.2] - 2026-12-29

### Fixed

- **Windows: keys arrive as keys again.** Conhost delivers key and mouse
  reports as records again (the ESC byte no longer goes missing), so arrow
  history, picker filters and Esc work; stray mouse-report fragments are
  filtered out, and a junk `/model` picker value closes the modal instead
  of being written to `config.json` (phi-agent-tui 0.9.1).
- **Screen refresh is no longer sluggish on slower machines.** The emission
  ring's per-write front trim is amortized over 64 KiB of pushes and the
  per-draw screen audit is sampled at 1 Hz — the capture semantics are
  unchanged (phi-agent-tui 0.9.1).
- **A blocked tool call is blamed on that call alone.** The turn's
  failed-calls list names the blocked tool instead of every batch-mate;
  batch results that ran still stand (agent-base 0.17.1).
- **A wide markdown table no longer collapses its widest column to three
  columns.** The column shrink now caps all wide columns at a common level
  (water-filling) so the fold is shared, instead of grinding the widest
  column down to one character per line (phi-tui 0.10.1).

## [0.20.1] - 2026-12-29

### Fixed

- **OpenRouter dialect: reasoning is no longer silently dropped.** The provider
  layer (llm-unified 0.3.4) now parses `reasoning` / `reasoning_details` alongside
  DeepSeek's `reasoning_content` in both streaming and non-streaming paths.
- **Vendor-prefixed model IDs resolve their brand profile.** OpenRouter IDs like
  `deepseek/deepseek-v4.1-flash` now get the right reasoning-effort handling,
  thinking flags and output ceiling instead of the capability-blind default.
- **DeepSeek cache-token usage is recognized** (`prompt_cache_hit_tokens` as a
  cache-read fallback).

## [0.20.0] - 2026-12-28

### Added

- **Tool dispatch aliases: hidden names resolve at dispatch.** Models
  trained on other agents' rosters habitually call `Bash` / `Write` /
  `Workdir` against a face that spells them `Shell` / `Edit` — a 350-task
  benchmark run logged 8 such calls, every one dead on `Tool 'X' not
  registered`. The aliases live in the registry but never in the tool
  schema, so the model-visible roster is unchanged; a stray call resolves
  to the real tool instead of failing. Argument adaptation is part of the
  mapping (`Write` omits `Edit`'s required `mode`, `Workdir` carries
  nothing), so the target tool's contract still holds.

### Changed

- **One install entry, region-agnostic.** The READMEs, the landing page
  and both installers agree on a single command per platform, served from
  a CDN in front of the release bucket. The installers race GitHub and
  Gitee for the release index and take whichever answers first — a
  mainland user no longer waits through GitHub's timeout, an overseas
  user never pays for Gitee's — and the loser stays a download fallback.
  `PHIMINT_MIRROR` pins one mirror and fails fast when it is down.

### Fixed

- **Windows: the binary runs on a clean machine.** The build links the
  CRT statically now: on a Windows without the VC++ redistributable
  (Server, LTSC, a fresh client image) the exe used to die with
  `0xC0000135` before `main()` — the installer succeeded and the binary
  still would not start.

- **The `/tools` panel knows dispatch aliases** — an alias is a row on
  its target tool (`alias → Shell`, ALIAS column), never a tool of its
  own, hidden and not resident.

- **Resident tools never drop from the face.** The roster caveat no
  longer lets a resident tool fall out when faces overlap; the opener is
  wired to the registry catalog.

## [0.19.0] - 2026-12-26

### Added

- **Three batch switches, so an unattended run keeps the closing
  discipline.** `--no-ask-user` strips the AskUser picker from the loaded
  face; `--red-test-guard` and `--throttle` force the two face-lite-gated
  guards on for one run. Nothing changes by default — the switches only
  remove what an unattended run cannot answer, and add back what it
  cannot do without.

- **A face without the AskUser picker.** `face-default-noask` is the
  default face minus AskUser, with the nudge off: the same resident set
  (`ToolSearch` / `Read` / `Edit` / `Shell` / `Cell` / `RepoMap`) without
  the question tool and without the nudge that asks for it.

- **`ui.resume_replay_limit` — the resume replay has a budget.** 256
  messages at each end by default (head + tail; the hidden middle stands
  behind one quiet marker row). `0` replays everything. The default is
  hand-written, so the budget cannot fall back to "replay everything" by
  accident.

### Changed

- **The system prompt ships in two styles, and the advanced-model list
  routes the principle one.** `principle` and `balanced` (the
  `general_v1` file) remain; the `scaffold` tier is withdrawn, so
  `--prompt-style` / `PHIMINT_PROMPT_STYLE` now take
  `auto|principle|balanced` and an unknown value fails at parse time.
  `auto` resolves by tier instead of by vendor: Claude's high tiers
  (`opus` / `fable` / `mythos` / `sonnet`) take the principle prompt,
  cross-vendor suffix signals do too (`-pro` / `-max` / `-ultra` /
  `-opus`, reasoning `-r1`), and everything else falls to `balanced`.
  Cheap suffixes (`-flash` / `-lite` / `-mini` / `-nano`) match nothing
  — the suffix patterns anchor on the expensive ones — and the bare
  flagship spellings (`gpt-5`, `o1`, `o3`, `o4`) are listed by name, so
  `gpt-5-mini` never inherits `gpt-5`'s tier. `agent.prompt_style` keeps
  `principle_patterns` and the per-model `overrides`.

- **The reply language rides the prompt style, not a per-request
  anchor.** The `<reply-language>` anchor (agent/language) is gone: the
  prompt style routing owns the reply language now.

- **RepoMap is a resident tool again.** It had sat behind ToolSearch and
  was effectively dead — 7 of 454 sessions used it since 2026-12-16,
  against 118 of 344 when it rode the face as `repo_map`. It is resident
  on `face-default`, `face-default-noask` and `face-lite`, and its
  description names the tools that exist (`Shell` / `Read`) instead of
  the retired `search` / `read_file`.

- **The theme config carries the syntax palette.** The config's theme
  section has no syntax keys yet, so the palette rides the base scheme
  like any unset key.

- **The resume boot hint names the session outright.** `↩ resumed session
  <id> — main model: … — Logs: …` answers "which session am I in" on the
  line itself instead of hiding the id inside the log path. A fresh boot
  keeps the plain hint.

- **The dependency floors moved with the family release.** `phi-agent`
  0.26.2 → 0.27.0, `phi-kernel-tools` 0.17.3 → 0.18.0, `phi-tui` 0.8.0 →
  0.9.0, `code-intel` 0.3.1 → 0.4.0, `phi-telemetry` 0.10.1 → 0.10.2,
  `agent-base` 0.16.4 → 0.16.5. The old floors no longer satisfy the new
  requirements, so adopting this release means a `cargo update` — the
  lockfile has to move with the family.

### Docs

- **The one-contract claim splits in two.** WIT + the Component Model
  are the in-process call gate for wasm only; MCP runs its own
  out-of-process JSON-RPC and scripts spawn subprocesses. What the three
  plugin forms actually share is the bookkeeping: one manifest, one
  namespace, the capability declarations and the approval ledger.

## [0.18.0] - 2026-12-24

### Added

- **Three system prompts, picked by the main model.** The prompt now comes in
  three styles — `principle` (a lean, principle-driven paraphrase of Claude
  Code 2.1.353), `balanced` (the previous hybrid prompt), and `scaffold` (an
  explicit checklist paraphrase of Hermes 2026-12-20). `mode: auto` resolves
  from the main model at engine build: `claude-*` gets `principle`, `*flash*`
  gets `scaffold`, everything else `balanced`. Pin one with
  `agent.prompt_style.mode`, or per model with `overrides` — a `lite` sub-agent
  can carry its own style. The style is resolved once, when the engine is
  built: a mid-session `/model` switch keeps the running prompt, a restart
  re-resolves it.

- **`--prompt-style` on the command line, `PHIMINT_PROMPT_STYLE` in the
  environment.** Both take `auto|principle|balanced|scaffold` and override the
  config for one process. Precedence runs CLI → env → config → auto, and an
  explicit `auto` resets a config-forced style while leaving the patterns
  alone. An unknown value fails at parse time rather than at boot, and an
  invalid environment value is logged and ignored.

- **`--headless` runs one turn and writes the result.** The same engine the
  TUI drives, one `run_turn` call, the result JSON, exit — no terminal, no
  event pump, no session boot. `--approval ask` and `--resume` are refused at
  startup, because a headless run has nobody to ask.

- **`--screen-probe` arms the screen-integrity forensics**, and it is on by
  default now: every session records what the agent believes it did to the
  screen, so a drift between the claim and the reality is a number rather
  than an argument.

### Changed

- **The tool face is four organs, not a long menu.** `Read` / `Edit` /
  `Shell` / `Cell` are the resident set; `write_file` (absorbed by `Edit`),
  `search` (folded into `Shell`) and `verify` (210 real calls, zero uses —
  LSP diagnostics inline on `Edit` replaced it) are withdrawn, and no name may
  bring them back. `face-default` carries 6 resident / 8 named-only / 3
  triggered tools; `face-lite` carries 5 / 8 / 3 with the full default
  catalog minus `AskUser`.

- **The identity stamp and the diagnostics panel are gone.** The model
  answers who it is directly, with a note when the provider changes under
  it. `Diagnostics` is gone too: `Edit` syncs the code to the LSP layer,
  which pushes concise `Code check` findings through the hidden ledger, and a
  missing LSP stays silent instead of reporting a false clean.

- **The finishing protocol is gone.** It was a checklist, and checklists
  invite deliberation where actions invite progress — the A/B measured
  fourfold thinking inflation for no extra wins. The face schema loses its
  `behavior.finishing` flag with it.

- **The prompts ship in plaintext.** The XOR build-script obfuscation and
  its stub file are deleted; the three style prompts are embedded with
  `include_str!`. An agent whose prompt you cannot read is an agent whose
  behavior you cannot audit.

- **The red-test guard lives in phimint.** The policy and its trigger
  conditions moved from `agent-base` into `agent::guard::red_test` with the
  wording unchanged. Product tool policies compose through `PolicyChain`
  (RedTest 40 / Rtk 30 / Trigger 20 / consent 10) and the react-loop guard
  installs through `GuardChain`.

- **Tool output keeps more of itself** — the diet went from 4K to 128K, with
  a tuning seam left in place.

- **The README leads with what the thing is**, not with the pitch. The
  feature list is five concrete paragraphs instead of five themed sections;
  the numbers and the quick start did not move.

### Fixed

- **A `--reasoning-effort` of `max` is accepted.** DeepSeek V4's top effort
  level was previously an unknown string, so it fell back to `medium`. An
  unknown string still falls back to `medium`.

- **The deferred tool set is bounded.** The opened deferred tools are now
  evicted cache-safely, and the tool face is frozen while volatile context
  moves to the request — a long session no longer accumulates an unbounded
  opened-tool set.

- **The pending-delivery probe sees children and bounded background work.**
  A session that finishes with something still in flight now reports it
  instead of going quiet.

- **A boot that names one quiet main model and one log path.** The banner
  tells you which model is answering and where the log is, without a wall of
  text.

- **The release kit's own bugs are fixed**: the acceptance gate looks in the
  right places, a dropped connection no longer reads as an unsynced mirror,
  and the winget step no longer lies about failure. Codeup is a first-class
  mirror in the release chain.

## [0.17.0] - 2026-12-13

### Added

- **The code road falls back to QuickJS when Python 3 is absent.** `code_cell`
  used to leave the tool menu on a machine with no Python interpreter, taking
  code execution with it. It now runs on an embedded JavaScript sandbox instead:
  same resident-session model (state survives across calls, intermediates stay
  out of the conversation), narrower surface — no filesystem, no network, no
  third-party libraries, so file work and network access go through `sh.run`.
  Python remains the preferred backend and is used whenever it is found; the
  CodeAct action road still requires it and resolves to the tool road without.
  The fallback ships ON by default (`code-exec-js` is in `default`), so a user
  who installs phimint on a box without Python gets a working `code_cell`
  rather than a notice telling them to rebuild. `--code-backend js` forces the
  QuickJS engine; `--no-default-features` still yields a binary with no code
  road at all.

- **A tool face per kind, selected by `--profile`.** The roster of tools a
  session carries used to be one flat table, so a batch run and an interactive
  session paid for each other's menus. `--profile` now selects the face, and
  behavior beats config.json: the profile decides what the roster contains,
  what each tool teaches, and what the enforcement layer allows. Two profiles
  ship embedded — `face-default` and `face-lite` — and the lite face drops
  diagnostics from the unattended runs. `agent.tool_face.deny` subtracts from
  whatever the profile allows.

- **`write_handoff` at rotation, and the handoff pipeline wired through.** A
  structured handoff block replaces the free-text note when the context
  rotates: fixed sections, an artifact index, and one structured write entry
  point. The rotation metrics now count what actually happened — the churn
  window and the two re-read baselines are numbers, not claims.

- **The first-byte watchdog has a knob.** `agent.llm_ttfb_timeout_secs` sets
  how long the shell waits for the model's first byte before it treats the
  transport as dead. The default is 600s; the wrap-up nudge is configurable
  and a one-shot task mode ends a turn without waiting for more.

- **The Windows Package Manager manifest is ready.** The manifest and its PR
  tooling live in the repo, and the upstream PR
  ([microsoft/winget-pkgs#505467](https://github.com/microsoft/winget-pkgs/pull/505467))
  has passed validation and is waiting on a community moderator — the package
  is not upstream yet, so `winget install hibuka-labs.phimint` does not resolve
  yet. Scoop is the Windows channel that works today.

### Changed

- **The output ceiling is 128K, not 24K.** The provider's limit was read from
  the wrong field, so long answers were cut far below what the model could
  return.

- **A dead JS worker flips the face.** The env-death markers still named the
  crate's old name (`jsexec`), so a QuickJS worker that died never matched
  and the model was told to retry code that could not run. The markers move
  with the rename (`codexec-js`), and the test now asserts the engine's real
  strings instead of a string that never fires.

- **Diagnostics no longer report a false clean.** The wait converged too
  early and a late finding was never rescued; both are fixed, so a green
  diagnostics verdict now means the pass actually finished.

- **A child kit only promises names its face declares.** The roster is
  rendered from the profile, so a spawned kit can no longer advertise a tool
  it does not carry.

- **The local-dev `[patch]` section stays out of the tree.** Six family repos
  had committed their local overlay — `[patch.crates-io]` and the sibling
  inline paths — which point at checkouts that exist on one machine only. Every
  CI clone failed to resolve them. The committed form now carries versions
  only, and the overlay lives in the working tree where it belongs.

### Fixed

- **A landing nudge before reasoning-only runs die.** A run whose turn budget
  was spent on reasoning alone now lands with what it has instead of dying
  mid-flight.

- **The unattended face no longer opens a browser.** `PHIMINT_NO_BROWSER=1`
  and `BROWSER=none` kill the browser tools; the canvas tests launch through
  the wire's own opener rather than a real browser.

- **The `rtk` face rewrites shell commands and says so.** The swap is
  announced instead of happening behind the model's back.

- **The frame-log trio is off by default**, and a `sessions.py` search tool
  joins it.

## [0.16.0] - 2026-12-04

### Added

- **`phimint doctor` — a verdict a CI can gate.** The provider-doctor's three
  progressive probe rings (offline / catalog / paid) run against the
  configured endpoint from the command face, and the command exits non-zero
  when any ring fails. `/doctor [full] [tool]` does the same in the TUI
  against the store's current state. A missing `${ENV:}` key reads as an
  empty key naming the reference, not as a mystery.

- **A model fallback chain, accounted per session.** A top-level `fallback`
  slot table names the models to try when one breaks. The lane that broke
  picks the chain — a sub-agent's model override walks ITS tier's slot — so
  a degrade is explicit configuration and never a silent landing on a weaker
  model. The trigger is narrow: 429, 5xx, timeout or an unreachable hop
  (the established "rate limit exceeded" wording counts as a true 429); a 4xx
  request error never does. Each entry is tried once, and exhaustion names
  every model that was tried. Degrade hops land in a process-global ledger
  (`SessionMetrics.custom.fallback`), so a session can account for them.

- **The ruler: purpose declarations, output withholding, and the scorer that
  measures them.** A tool call can now declare WHY it happens — one short
  phrase — and a tool that returns a very large output can be withheld and
  then released by repeating the identical call. The scorer measures both:
  the purpose's quality (too long, or pasted code) and the withholding's
  effect, so the claims are numbers rather than assertions.

- **A per-kind whitelist for the child's tools.** The child kit used to be an
  exclusion table — everything write-shaped was barred and a write exemption
  gave it back — so a spawn kind had no say in what it could hold. The face
  is now positive: each spawn kind names the tools it may hold, the
  research kinds are hard read-only, and only the executing kinds get the
  mutating set. Both tables derive from one business roster, so a manifest
  can neither name a phantom tool nor miss a resident one.

- **Endpoint presets in the `/model` picker.** The shelf grows the preset
  rows (`preset:{id}` answer keys that cannot collide with model names), with
  the stable rows first and the experimental pair pinned last and marked.
  Adding a provider stays one data row. An `api_key` `${ENV:VAR}` reference
  travels verbatim through the preset and resolves only at provider build,
  so saving a preset writes the reference and never the resolved secret.

- **Copying works without a clipboard daemon.** A headless box or an SSH
  session has no local clipboard, so `Ctrl+Y` used to die with "clipboard
  unavailable" even though the terminal in front of you can hold the text.
  The shell now falls back to the terminal's own clipboard (OSC 52);
  `ui.osc52` is the knob (`auto` by default: the local clipboard first, OSC
  52 only when there is none).

- **`phimint completion <shell>`.** The shell's own completion for the CLI it
  parses, rendered from the same command tree the binary reads — so the
  completion cannot drift from the CLI.

- **The release signature is verified before the binary is replaced,** and a
  release without the signing key STOPS rather than shipping. The release key
  is a real key now, and the script's flags were wrong before.

- **A regression ratchet.** Three gates that fail when quality moves
  backwards: a test-count baseline (red on a lost test or a lowered
  baseline), a canary self-check (injects a must-not-compile file and
  asserts the diagnostic names it — a red caused by something else is not
  proof of life), and a family-layer check (a reverse dependency edge in the
  family is red).

- **A one-shot benchmark baseline.** One command measures cold start,
  memory, binary size and idle cost, takes medians over N runs, and
  footnotes the host CPU/RAM/OS, the date, the per-metric N and the binary
  sha — so any published number traces back to the run that made it.

### Changed

- **The coverage job reports; it never gates.** The old job uploaded to a
  third-party service and failed the build below a floor — a floor produces
  padding tests. Coverage now reports to a self-reported badge endpoint, and
  the boot path got its own end-to-end suite (line coverage 85.19% →
  90.22%), because the boot's dispatch was unreachable from the library's
  unit tests.

- **The tool display has exception lists, and `--verbose` shows everything.**
  A hidden call hides its result too — the screen keeps the conclusion layer
  and the evidence layer lives one `/audit` away — and the lists are one
  config file. `-v` ignores the lists for the run: every tool call and
  result row draws.

- **A missing config key names the command that sets it.** The boot error
  carries the exact `export NAME=…` (unix) or `setx NAME …` (windows) to
  run, spelled by one function that the boot error and the preset setup note
  both quote — so the two surfaces cannot drift into different hand-typed
  variants. An unknown top-level key is named too, with the typo called out,
  instead of vanishing into the defaults.

- **The sub-agent brief names the workspace-root authority and the wake
  contract.** A brief writes workspace paths relative to the workspace root
  (the root is injected into every child as fact and is the only path
  authority), and a child whose report is expected ends its turn rather than
  polling `list_agents` to wait.

- **A bare 继续 resolves to the goal, not the ledger's tail.** A finished
  smoke task once grew a five-repo commit chain nobody asked for: the
  activity ledger had no goal anchor, so a content-free "继续" resolved by
  salience onto the ledger's tail, and the base prompt carried a
  reassurance that overrode it. The prompt now anchors on the goal, and a
  content-free continuation is not a licence to keep going.

### Fixed

- **The approval ladder cannot be reordered by hand.** A source-scan guard
  over the product forbids hand-written ordering of the approval mode —
  manual `Ord` impls, comparison helpers, discriminant ordering — so
  "stricter" always means the same thing. The guard was verified against a
  seeded violation.

- **The PTY gate asserts what the product does, not what it did.** The boot
  path's own end-to-end suite drives the real binary.

## [0.15.0] - 2026-11-27

### Added

- **AtomGit is a release channel.** Every release now uploads its assets to
  AtomGit alongside GitHub and Gitee — the same binaries, manifest, installers
  and checksums — and the release run keeps the China mirrors in step.

- **Scoop is a channel, and the install page knows your platform.** The landing
  pages detect the visitor's platform and put the matching command first; the
  Scoop bucket carries phimint, so `scoop install phimint` works on Windows
  next to brew, npm, cargo and the curl one-liner.

- **phimint owns its memory write-path limits.** The framework carries the
  mechanism and its defaults; the product now sets the caps itself, in one
  place: the entry hook at 80 characters, an entry body at 3000, the index at
  10 KB, and 500 stored entries. The numbers are no longer inherited
  invisibly.

### Changed

- **The README opens with one sentence that says what phimint is.** It used to
  open with the framework it is built on; it now opens with the thing a
  newcomer came for: a single Rust binary, no Node.js or Python to install,
  and a full coding task on a 1-core, 1 GB machine. The second sentence says
  where that comes from — the agent runtime is [phi-agent](https://docs.phiagent.dev/),
  a framework released on its own. The README then keeps only what earns its
  place: the feature list, the install path, two worked examples and a short
  quick reference. The full reference — every flag, every key, the tool
  surface, the session files and the internal layout — moved to
  `docs/USAGE.md`. The English README is 229 lines; it was 392.

- **The landing page says the same thing.** The hero line on both the English
  and the Chinese page now carries that sentence. The Chinese page keeps its
  media-coverage line (the Xuanwu community recommendation); the English page
  does not carry it.

- **winget is off the pages.** The winget manifest is not upstream in
  `microsoft/winget-pkgs` yet, so `winget install` still fails. The landing
  pages and the README no longer offer it as a channel; the five that work
  (curl, brew, scoop, npm, cargo) do.

- **The GitHub repository says the same thing.** The About box carried a list
  of mechanisms ("multi-agent fan-out, LSP-powered fast inner loop…"); it now
  carries the one-liner, and the topic list gained `ai-agent`, `coding-agent`,
  `mcp` and `codeact`.

- **GitHub speaks English; the China mirrors speak Chinese.** GitHub keeps the
  English README and manual. The Chinese README and manual now ship with the
  Gitee and AtomGit mirrors — the AtomGit copy carries that platform's badge
  and a link back to GitHub — and the English README points at both mirrors in
  one line.

- **The family moves with the product.** `phi-agent` 0.25.0, `phi-agent-tui`
  0.6.0 and `phi-kernel-tools` 0.17.0 — the release line that carries the
  memory write-path limits and the scroll-arrow guard into phimint.

### Fixed

- **The wheel hint rides the tips band.** On macOS Terminal.app the wheel
  stops scrolling the transcript unless View → Allow Mouse Reporting is on —
  a setting the terminal keeps for itself. The warning only rode the boot
  notice at the top of the transcript, which is exactly where an unscrollable
  view cannot reach it. The recovery path (`fn+Up` / `fn+Down`) now also
  rotates in the always-visible tips band.

- **Scrolling no longer flips your input history.** On FinalShell (macOS) one
  wheel gesture arrives as a wheel event plus a synthesized bare ↑/↓; the arrow
  half reached the composer and jumped to an old input, so scrolling read as
  "the composer suddenly holds yesterday's line". phimint now drops the arrows
  that ride in with a wheel gesture, and leaves real keystrokes — and
  Alt+↑/↓ cursor movement — alone.

## [0.13.0] - 2026-11-23

### Added
- **The supported-platform floors are stated, and kept.** README (English
  and Chinese) now names the minimum platform for every prebuilt binary:
  Linux glibc 2.28+ (Ubuntu 20.04+, Debian 11+, Rocky/Alma 8+, Fedora 33+),
  Windows 10 1809+ (the installer needs PowerShell 5.1+), macOS 12+. The
  Linux binaries are linked against glibc 2.28 so they actually start on
  those older distributions, the macOS binaries are pinned to
  `MACOSX_DEPLOYMENT_TARGET=12.0`, and the release build smoke-tests the
  Linux binary on Rocky Linux 8 — a binary that cannot start on the floor
  it claims stops the release instead of shipping. Source installs
  (`cargo install`) follow your own toolchain and are not bound by these
  floors. The CI test suite now runs on Linux, macOS and Windows instead
  of Linux alone.

### Fixed
- **The confirm box shows the path that actually runs.** The `add_tool`
  confirmation rendered the argv with Rust's debug formatting, so a Windows
  path came out with every backslash doubled — a human read
  `C:\\Users\\me\\tool.exe`, which is not the path the tool would run. The
  argv is now listed one element per line, verbatim. The confirmation exists
  to show the full picture; a picture that misstates the path is worse than
  no picture.

- **The uninstall finishes on Windows, even under a live session.** A running
  session holds its log file open, so the atomic rename that moves the data
  tree out of the way is refused with a sharing violation, and the sweep that
  follows is refused too. That refusal was treated as a fatal error, so
  `phimint uninstall` aborted with the binary still in place and the data
  tree still in place — the same shape as the 2026-11-21 failure it was
  written to prevent. The rename and the sweep are now retried (a writer
  that is mid-write loses the race only for a moment), and a leftover is
  reported with the exact command to remove it by hand instead of aborting
  the run. The steps that follow — the PATH entry, the rc block, the binary —
  now happen either way.

- **The model-route audit directory lands where it belongs on Windows.**
  The audit path was resolved from `HOME` and then `USERPROFILE` as two
  separate lookups, and when neither was set it became an empty path — the
  audit files were then written into the process's current directory,
  which on Windows is the project root. All home resolution now goes
  through one helper (`dirs::home_dir()`), and when no home directory
  exists it warns and falls back to the system temp directory: an
  absolute, visible place, never a silent relative one.

- **A tool registered late is openable by name.** The `activate_tool`
  opener was mounted before the tool registry knew about the tools
  registered afterwards (the multi-agent, `add_tool` and canvas tools), so
  asking for one of them came back "not mountable" even though the roster
  promised it. The opener now shares the registry's deferred-definitions
  catalog, so every tool the roster names can be opened.

### Changed
- **The sub-agent task wall is 120 minutes, not 10.** A sub-agent that ran
  past ten minutes was hard-stopped and its findings were thrown away.
  The wall is now two hours and acts as a backstop only — the model
  watches its own sub-agents through `list_agents` and stops a stuck one
  with `close_agent`. A child that does hit the wall now writes up what
  it found before the stop, and that report reaches the parent instead of
  being discarded with the run.

## [0.12.2] - 2026-11-21

### Fixed
- **The binary is actually deleted on Windows.** The delete helper handed
  `cmd` a path quoted for the C runtime (`\"C:\…\"`), which cmd does not
  decode, so `del` failed silently and the binary survived every Windows
  uninstall. The command line is now passed raw.
- **A binary the user cannot unlink names the way out.** `install.sh` can
  install into `/usr/local/bin` with sudo, and the binary is then
  root-owned: the failure now names the `sudo rm` that finishes it, and
  warns off `sudo phimint uninstall` (sudo's HOME is `/root`, so the
  user's own `~/.phimint` and the PATH block in their rc file would be
  skipped).

## [0.12.1] - 2026-11-21

### Fixed
- **`phimint uninstall` no longer dies halfway.** The data tree is renamed out
  of the way before it is swept, so a running session writing into it can no
  longer break the walk with "Directory not empty (os error 66)" — the
  2026-11-21 run deleted the binary, left 900M behind and never cleaned the
  PATH. The binary is removed last, so a failed uninstall stays retryable.
- **Leftover hints name a command the platform has**: `rm -rf` on Unix,
  `rmdir /s /q` on Windows.

### Added
- **Live sessions are named before anything is deleted.** A session still
  holding its lock is listed in the prompt, and deleting under live sessions
  takes a second confirmation that defaults to no.

### Changed
- **The install and first-run guidance shows both api_key ways** — a literal
  key, or a `${ENV:VAR}` reference that keeps the secret out of the file —
  next to a quick-start config (one provider, all three tiers) and an
  advanced one (a provider per tier).
- **The documented install one-liners carry no parentheses.** A trailing
  `# Gitee (China)` comment broke the paste in a shell that does not take the
  `#` for a comment start: zsh parsed `(China)` as a glob and died with
  "unknown file attribute: C" before the installer ran.

## [0.12.0] - 2026-11-20

### Added
- **The tool face is pinned.** Twenty-three tools are mounted and fifteen
  are named only, and the count is a test — mounting one more is always an
  explicit change, not a side effect of a regex edit.

- **The tips channel actually ships.** `tips.json` is a release asset served
  by both mirrors (the channel had been 404'ing silently since day one),
  and the client races the endpoints — first answer wins — and warns on
  total failure instead of quietly keeping the built-in tips.

- **Secrets stay off disk in `config.json` too.** An `api_key` may be a
  whole-value `${ENV:VAR}` reference (the same rule the external tools
  already enforce): it resolves from the environment at use, the file keeps
  only the reference — so the config is safe to commit to a dotfiles repo.
  A missing variable is named at boot instead of failing at auth time.

### Changed
- **The mirrors race instead of queue.** The checker, `phimint update` and
  `install.sh` probe every endpoint at once (first to answer wins) and fall
  back to the other mirror's asset on a stalled download — an unreachable
  mirror costs one connect timeout, not the whole attempt.

- **Verification is advice, not a gate.** The verify gate that held a
  hand-back until there was a green compile newer than the last edit is
  off: a hand-back trusts "report outcomes faithfully". The miss it guarded
  (done said over code never rebuilt after the last edit) costs one user
  round-trip; a gate misfire can cost a whole session, and the miss shrinks
  as models improve while the friction does not. The `verify` tool, the
  evidence ledger and the gate stay in the tree, dormant —
  `notes/verify-gate-design.md` records the criteria a restore would take.

### Fixed
- **Self-update works on Windows,** and the installer index is read as
  bytes.

- **A prerelease build is no longer offered a downgrade across a major.**
  A user on `1.0.0-beta.1` was told to "upgrade" to a stable `0.12.0` — a
  backwards step across the boundary the beta was cut to cross. The
  prerelease-to-stable handover itself still works: `1.0.0-beta.1` is offered
  `1.0.0` when the stable manifest catches up.

### Added
- **A versioning policy, written down.** phimint is on 0.x: every release
  installs and self-updates, but the public API is not guaranteed to be
  backward compatible until 1.0. Library users are told to pin the exact
  version. The policy also records what the release-channel fields
  (`channel`, `mandatory`) do and — currently — do not do.
  See `docs/versioning-policy.md`.

### License
- **Dual-licensed as MIT OR Apache-2.0.**

### Dependencies
- **Breaking (dependency):** `agent-base` 0.15.0 → 0.16.0, `phi-agent`
  0.23.0 → 0.24.0, `phi-agent-tui` 0.4.1 → 0.5.0, `phi-kernel-tools`
  0.15.0 → 0.16.0, `phi-tools` 0.10.0 → 0.11.0.

## [0.11.0] - 2026-11-16

### Added
- **The hand-back can wait for the work to land.** The wrap-up now has a
  window: `window_turns` replaces `max_silent_turns` (an internal field, no
  outward API change) so a session that is mid-work is nudged when the
  model has produced nothing to hand back, instead of handing back an
  empty report.

- **Validation is weighed against how the session is running.** The
  verification gate asks whether a change is worth validating *here* — a
  read-only survey is not a code change, a merge is not a verification
  step, and a wait on a sub-agent is not a change either.

- **The prompt says when delegation is worth it.** The delegation list
  carries the case for *and* against handing the work to a sub-agent, so
  the model can decide instead of always delegating or never delegating.

### Fixed
- **The Python probe stats instead of spawning.** On Windows, probing for
  the interpreter used to spawn a process and scan `PATH` × `PATHEXT`,
  including the WindowsApps store aliases — slow, and it could start a
  store install. It now asks the filesystem.

- **The session base directory resolves from the user's home first.**
  `HOME` wins over the fallback, with `USERPROFILE` as the Windows
  fallback.

- **A report-shaped request delivers a report, not a picker.** The prompt
  no longer offers choices when the user asked for an answer.

- **The memory index stays out of the always-on prompt.** It is loaded
  when needed rather than carried in every turn.

### Changed
- **The voice rules landed, and the title names what was asked.** Prompt
  wording fixes across the agent's own voice, the validation scoping and
  the delegation list.

## [0.10.0] - 2026-11-14

### Added

- **The agent can answer a terminal that is waiting for input.** A new
  `task_input` tool feeds a running PTY task: the model reads the screen,
  decides what the prompt is asking, and sends the answer. Three policy
  tiers govern what may be sent — a deterministic safe answer goes straight
  through, a free-form answer asks once and then remembers, and the hard
  boundary (password, 2FA, ssh host key, unknown prompt) sends **nothing** and
  hands the turn back to you. The prompt's shape is detected, not guessed:
  the detector is a pure matcher over output tails that reports what the
  prompt is, and never decides what to answer.

- **Answering a prompt is not the same as approving a tool, and the approval
  gate now says so.** The mode switch governs tool approvals — may the agent
  run this command, write this file. Answering an interactive prompt speaks
  *for you*, so "auto" (do not stop me) does not cover it: a consent asks in
  every mode except deny. Deny still stops everything.

## [0.9.0] - 2026-11-13

### Added

- **The work has to compile before it is handed back.** A new `verify` tool
  runs the project's own compile-level check and reports the compiler's
  **real exit code** — spawned directly, never through a shell, so
  `cargo check 2>&1 | tail -40` cannot launder a failed build into a
  success. A gate then asks one question at hand-back time, whether there is
  a green light *newer than the last edit*. If not, the hand-back is
  intercepted once, and after that it carries a visible marker instead of
  failing the run — a stubborn agent never kills the session. Prose and
  configuration never trigger it. Only code that has to compile does. Which
  command runs is read off the project itself — its own config, then a slot
  it already fills in, then the language default — so nobody is asked to
  configure anything and the model is never allowed to pick the command it
  is graded by.

- **A model picker that knows what each model is for.** `main`, `lite` and
  `advanced` are tiers, not just names: `/model` switches the tier the session
  serves, the cheap guard judge stays pinned to `lite` (an unconfigured `lite`
  follows `main`, so a single-model setup keeps working), and spawned
  sub-agents anchor at the boot tuple instead of chasing the parent's picks
  mid-flight. One resolution rule feeds the boot provider, the session and the
  picker, so a pick can never leave them disagreeing — and a tier pointing at
  another vendor's endpoint never inherits the main tier's key or wire format.

- **First run asks before it talks to anyone.** A first-run gate explains what
  is needed and where to put it; `phimint config` reads and writes the config
  (a secret can arrive on stdin so it never lands in shell history); and a
  refused key turns into exactly one runtime notice naming the endpoint, the
  masked key and the file to edit — instead of a silent 401.

- **One command installs it.** The install script puts the binary in its one
  slot and writes a starter config; `phimint uninstall` — or the same script
  with `--uninstall` — removes exactly what was installed, on macOS, Linux and
  Windows alike.

## [0.8.0] - 2026-11-09

### Added

- **Your model choice survives restarts.** `/model` used to reset on every
  launch; now the switch writes one top-level `model` selection pointer into
  config.json and the next boot serves the pick. The `main`, `lite` and
  `advanced` definitions never move — the pointer overrides `main` while it is
  there (an unconfigured lite or advanced follows the effective main — the
  pointer while one is set), and clearing it in `/model` deletes just the
  pointer. A pointer you placed by hand is kept
  and named. A `--model` or endpoint passed on the command line stays session
  policy and is never written to the file. Typed names nothing vouches for
  come back with a spelling warning.

- **Paste a screenshot with Ctrl+V.** The composer takes an image paste (the
  terminal keeps Cmd+V for text) and attaches it to your message. Whether the
  live model can actually see it is answered from the model registry's own
  fact — a model the registry has never heard of answers "unknown" rather than
  a guess.

- **The model says its own name** — the prompt names the live model on every
  turn, and "which model are you?" routes to a `current_model` answer that
  beats conversation history — weaker backends used to echo a model name from
  earlier in the conversation even after a switch.

- **Questions get a chat-about-this door.** When the agent asks with a picker,
  you can type a question back instead of choosing. Your words come back to
  the model verbatim, and the model answers them before carrying on.

- **Long shell output spills instead of vanishing.** Output that overflows the
  tool budget spills to the session's artifact store and is fetched exactly
  like a code-cell artifact, instead of ending in a truncation marker.

- **Your sent inputs come back on `Up`.** The composer keeps what you send and
  brings it back with `Up` / `Down` (your current draft cycles along), filtered
  to the workspace you are in. One file backs it —
  `~/.phimint/input-history.jsonl`, created 0600 inside a data directory
  created 0700.

- **You can select text with the mouse — character by character.** Press and
  drag over the transcript selects exactly what is under the pointer instead of
  whole lines; the right-click menu copies it. A wide CJK glyph selects whole
  (never half), a double click takes the word, a triple click the block, and
  dragging past the edge scrolls the view.

- **The plan block follows the tail.** When the agent updates its plan, the
  block moves to the end of the output instead of being replaced where it
  first appeared — a long session no longer scrolls the plan out of sight.
  Reading above the change does not move the screen.

- **The agent can look at a picture.** A new `read_image` tool takes a local
  path or an http(s) URL and puts the image on the wire. Oversized images are
  scaled to fit the gateway's request limit, and one that cannot fit is
  refused with the numbers that say why.

### Fixed

- **Two skills with the same name no longer shadow each other silently.** The
  duplicate is reported instead of one quietly winning.

- **`/resume` writes to the right session.** The rotation archive, the
  notes, the code journal and the captures were built once, with the launch
  session's id copied into them, so a mid-session switch kept writing the
  abandoned session's directories — the resumed session's audit stream
  landed in the bootstrap session's tree. The stores now share one
  re-pointable session scope, re-pointed once per session.

- **`agent-works` compiles with the `multi_agent` feature alone.** A file
  split left the `Arc` import gated on the `memory` and `skill` features
  only, so the multi-agent build paths had no `Arc` in scope and the crate
  failed to compile with `multi_agent` enabled but the other two disabled.

### Changed

- **The canvas surface speaks English** — the status line, the option labels
  and the pick marker the model reads (`(canvas pick)`) are English now; the
  design-canvas skill's decision sections follow.

- **The task panel draws a rule, not a box** — the frame keeps its top rule
  — the row count and the close hint still ride it — and drops the sides
  and the bottom, so the rows read as a section rather than a box.

- **The live phase word and its hint wear different colors** — the process
  row's phase word (`thinking...`) takes the brand's bright warm; the
  parenthetical hint beside it (`(Ctrl+C cancel)`) drops to the gray hint
  slot. The mode badge keeps its own warm step.

- **Task names get the room they need.** The name column widened from 16 to
  28 columns and the files column from 8 to 12, so a long task name shows
  whole instead of being ellipsized. The squeeze order is unchanged.

- **The tips line tells the truth about newlines** — the newline hint is Ctrl+J
  (Shift+Enter never arrived in the terminal), and the tips mention Ctrl+V for
  screenshot pastes.

- **Duplicate skill names are no longer silent.** When two skill directories
  answer to the same name and their content diverged, the startup log says
  which one won.

## [0.7.1] — 2026-10-31

> 0.7.0 was yanked: its Windows build did not compile (see below). 0.7.1
> carries the same features plus the fix.

### Fixed

- **Windows build** — the terminal-restore mechanism used POSIX `termios`
  and signal calls directly, but `libc` is a Unix-only dependency, so the
  Windows binary failed to compile. The repair now lives behind a
  `cfg(unix)` gate and Windows gets no-ops for the same two entry points:
  there is no line discipline to restore there, and the API is unchanged on
  every platform.

  CI now compiles the crate for the Windows target on every push, so a
  platform-only break is caught before a release reaches crates.io — the
  5-platform build used to run *after* the publish.

## [0.7.0] — 2026-10-31

### Added

- **CodeAct (`code_cell`)** — the agent runs code in a resident Python session.
  One call is one step of cells sharing one session, so state (variables,
  imports, functions) survives across calls. Mechanical multi-step work —
  bulk edits, renaming, data wrangling — now rides a short cell script
  instead of a long chain of single-purpose tool calls. The engine is behind
  a compile-time kill switch: `--no-default-features` drops it from the
  binary entirely.
- **Desktop capability pack (`desk.*`)** — the agent can look at and move the
  pointer on a real desktop. The pack is mounted at the assembly point, never
  inside the engine, and the model names the device methods it wants.
- **Device consent, posture B** — *looking* at the desktop and moving the
  pointer never asks; changing the machine asks every time, through the same
  approval gate the tool path already uses. The consent line says who is
  holding things up and that the page has no button to press, so a model
  never goes hunting for one.
- **Interaction channel** — the `ask_user` picker and the consent gate share
  one live channel, so a question asked mid-run and a consent request both
  land in the same popup with the same ledger.
- **Terminal restore** — if phimint dies without its normal exit path, the
  terminal is put back (raw mode, alternate screen, mouse reporting,
  bracketed paste) instead of leaving the shell in a broken state.

### Changed

- **Browser tool face per turn** — the browser suite is loaded per turn by
  usage scenario: the design-canvas self-check only ever needs the canvas
  group, while full browser automation takes the whole suite. The menu you
  see now matches what the run actually needs.
- **`repo_map` carries file sizes** — the outline header states each file's
  line count, so "read the whole file or just these symbols" is decided from
  one call.
- **Tool results can carry pictures** — a tool result that hands the model
  something to *look at* (a screenshot, a rendered diagram) delivers the image
  beside its text, and the picture rides the persisted transcript, so a
  session resumed later still hands the model what it was shown.

### Fixed

- **Design-canvas consent wording** — the awaiting-consent line no longer
  reads like a task, which had sent a live model hunting for a button that
  is not on the page.
- **Compare view** — the design-canvas compare link appears as soon as there
  is a version behind the current one, instead of only when two versions are
  already on screen.

## [0.6.0] — 2026-10-24

### Added

- **Design canvas** — the agent shows you design options in your browser and
  you click to pick. `canvas_open` / `canvas_push` / `canvas_close` push 2–4
  candidates as a screen (layout mockups, option sets, comparisons); your pick
  comes back as a real user turn. The browser opens only after a one-time
  consent — never a standing grant — and a `y` that lands after the canvas
  closed recovers (rebind + the new URL) instead of printing a dead link.
  Busy clicks queue at the turn boundary and ack as queued with their labels;
  a canvas move to a new port is announced in the transcript. While a screen
  awaits your pick the run parks: the agent never decides your design choices
  for you.
- **`ask_user`** — the agent asks you a concept question right in the terminal
  picker: 2–4 candidates as label + note rows, one shot per question, Esc =
  skip is an answer. Approval-wired and pause-aware (your thinking time never
  burns a tool budget).
- **design-canvas skill** — design-to-page laws for turning a settled mock
  into a page: Ant Design default floor (a user-named stack wins and gets
  named in the decision record), mechanical translation of the mock with no
  embellishment, theme tokens on every visual surface, npm mirror retries.

### Added (UI)

- Upgrade notices are committed into the transcript — the status slot dies
  with the alt-screen and the hint used to evaporate.
- Startup notice when PATH holds more than one `phimint` binary, marking the
  running one (a stale `~/.cargo/bin` shadowing `~/.local/bin` made
  `--version` contradict the installer).

### Changed

- Family dependencies: `phi-agent` 0.19.1, `phi-kernel-tools` 0.11.0 (file
  tools expand `~`), `phi-tools` 0.7.0 (lazy browser — the agent drives its
  own Chrome to look at what it just showed you), new `phi-canvas` 0.1.0;
  the family aligns on `agent-base` 0.11.0 (per-call timeout budgets).

## [0.5.0] — 2026-10-18

### Added

- **External tools** — plug your own tools into the agent. Three shapes behind
  one phi-tool contract (WIT + Component Model): MCP servers, user scripts, and
  wasm plugin packs. `/connect` attaches an MCP server (Streamable HTTP and
  stdio), `/tools` shows every tool's source, namespace and tier with one-key
  disable, and `plugin add` / `plugin remove` manage plugin packs with the
  capability manifest shown at confirm time. A built-in catalog offers common
  servers as one-line adds; a setup wizard parses pasted config and extracts
  secrets into `${ENV:VAR}` references — literal secrets are never written to
  disk, and a missing variable is named on the spot at connect time.
- **`add_tool`** — the agent can write and register a tool for you (root-only).
  The confirmation card shows the full picture (argv, absolute path, timeout)
  before anything lands; literal secrets and malformed entries never reach the
  card. Registered tools hot-refresh into the next turn's tool list.
- **External-tool approval ledger** — per-tool tiers (always-ask / allow / deny)
  keyed by identity (`mcp.` / `script.` / `plugin.` namespaces), persisted to
  `~/.phimint/approvals.json`, fail-closed. Sub-agents never see external tools
  (the namespaces are dropped from spawn sets with a warning).
- **Workspace-scoped resume** — `/resume` restores a session with its full
  history and its home workspace (cwd + provenance) back in place.
- On quit the session is replayed onto the terminal, so the scrollback shows
  what just happened.
- A tips line under the transcript and a flat wordmark lockup in the banner.

### Changed

- The bottom status bar is Claude Code style: the mode badge reads `auto mode
  on` / `ask mode on` / `deny mode on` with `(shift+tab to cycle)` behind it
  (auto and ask share the brand warm color; only deny is red), and the right
  slot carries the upgrade hint or the scroll position. The composer sits
  flush between its rules, with no blank rows around it.

### Fixed

- Popup decision buttons are never clipped: the popup's bottom row is
  guaranteed visible and overflow trims away from it.
- Approval popups can no longer be answered by a single stray key — decision
  keys need focus or a modifier.
- Long notices no longer garble the transcript when the terminal is resized:
  old wrap continuation fragments are dropped precisely (wide chars included).
- `Ctrl+L` forces a repaint, and resize/paste no longer lose visibility —
  the user-turn state is committed at the send site, so the spinner can't
  outlive a turn (phantom spinner fix).
- Script tools whose file is missing (or not executable) are refused at
  install time instead of installing silently.
- `add_tool` no longer trips a fake 600s timeout when the tool registers
  itself mid-call (registry lock fix upstream), and the TUI no longer hard
  freezes when an MCP child clobbers the terminal (children spawn detached;
  a termios guard probes for external clobber).

## [0.4.1] — 2026-10-12

### Fixed

- npm installs on Windows actually get a binary. The Windows platform package
  is now `phimint-windows-x64`; the old name `phimint-win32-x64` was blocked
  by npm's spam detection on every attempt since 0.2.0 and never published,
  so `optionalDependencies` silently skipped it and `npm install -g phimint`
  left no binary behind. The launcher maps npm's `win32` platform token to
  the new package name.

## [0.4.0] — 2026-10-11

### Added

- `Shift+Tab` toggles the approval mode mid-session (`auto` ⇄ `ask`; from
  `deny` the first press enters `ask`). The flip takes effect on the next tool
  call — no restart, no rewiring. Entering `auto` resolves any pending prompts
  so a run is never left blocked on a confirmation. The status bar badges the
  live mode: `[auto]` green / `[ask]` yellow / `[deny]` red.
- Write-capable sub-agents. `spawn_agent` can request write capability per
  spawn (`tools: "write"`, or a `coder`/`tester` preset); default spawns stay
  read-only. Write-capable children work disjoint file sets under a file lock
  (a colliding file reports `file locked by <agent>`), and in `ask` every
  child write prompts in a popup naming the requesting sub-agent.

### Changed

- Approval wiring is now a single live gate (policy + handler behind one
  shared mode switch) instead of mode-fixed wiring built at startup.
  `--approval` only sets the initial mode; sub-agents follow the live mode
  through the parent-policy delegation chain.

## [0.3.0] — 2026-10-10

### Added

- `phimint uninstall` — remove phimint and the data it left behind. The binary
  goes back to whichever channel installed it (`brew uninstall` / `npm
  uninstall` / `cargo uninstall`, or self-delete for standalone installs), then
  `~/.phimint/` (config including the API key, sessions, history, notes) is
  deleted. `--keep-data` leaves the data directory alone; `--yes` skips the
  confirmation prompt. On Windows it also drops the PATH entry `install.ps1`
  added.

### Removed

- The parked verify-before-deliver gate (`src/gate.rs`) and its `verify` tool —
  the middleware never ran in the agent loop; compile/test feedback belongs to
  the agent's normal build loop.

### Fixed

- Install one-liners in the READMEs: raw.githubusercontent serves 451 for
  `.sh` / `.ps1`, so the mainland-China lines now fetch from
  `releases/download/latest`; Homebrew installs via the tap as
  `brew install hibuka-labs/phimint/phimint`.

## [0.2.0] — 2026-10-07

Distribution release — install phimint without a Rust toolchain, on every
major platform, with mainland-China mirrors.

### Added

- Prebuilt binaries on every release: macOS (arm64 / x64), Linux (x64 /
  arm64) and Windows (x64), published via GitHub Releases
- One-click installers for machines without Rust: `install.sh` (Unix) and
  `install.ps1` (Windows) — download, checksum-verify and install to
  `~/.local/bin`, no build step
- Dual-source distribution: GitHub + Gitee mirror for mainland China.
  Installers, release assets and the update manifest all fall back to Gitee;
  `PHIMINT_MIRROR=gitee|github` forces a side
- Homebrew support: `brew install phimint` from the `hibuka-labs/phimint` tap
- npm support: `npm install -g phimint` (pnpm / yarn work too) — esbuild-style
  platform packages with no postinstall scripts, so registry mirrors pick
  them up automatically
- `phimint update` — upgrade from inside the app: self-replaces standalone
  installs (sha256-verified download + atomic replace), or prints the right
  upgrade command for brew / npm / cargo installs. `phimint update --check`
  reports without upgrading
- Release manifest v1 extended with per-platform `sha256` (older clients
  ignore the field); update checker falls back across manifest endpoints
- Windows support as a first-class target (installer, binaries, self-update
  guidance)

### Changed

- `install.sh` now installs prebuilt binaries instead of building from source

## [0.1.0] — 2026-10-07

First public release — a terminal AI coding agent built on phi-agent.

### Added

- Streaming TUI (ratatui + crossterm): fixed bottom composer, token-by-token
  streaming, inline tool calls, live shell output, approval popups, startup
  banner with light/dark terminal detection
- Slash commands: `.claude/skills`-compatible skill injection; `/resume` with an
  interactive session picker
- Pull-based context: `repo_map` (tree-sitter index) + `search_content` (ripgrep)
- LSP fast inner loop: lazily started per-language servers with
  `file:line:col` diagnostics and shell fallback
- Multi-agent fan-out with push-based fan-in: `spawn_agent` sub-agents deliver
  full reports at end of turn; live task panel with a hard per-task timeout
- Three approval modes (`auto` / `ask` / `deny`); sub-agents inherit the mode
  and can never write
- Guardrails: reasoning-only spin correction, max-turns nudge, provider
  truncation guard, tool-output size cap
- Multi-language support via `code-intel`: Rust, TypeScript, JavaScript, C, C++
- Session observability: per-turn event JSONL, `session.log`, token metrics
- Auto-update checker with `/upgrade` command and manifest endpoint fallback
- Dark/light theme support; transcript typography with wide-glyph (CJK) wrapping
