# phimint Privacy Policy

**Effective 2 January 2027** · also published at <https://hibuka-labs.github.io/phimint/privacy/> (中文: <https://hibuka-labs.github.io/phimint/privacy/zh/>)

phimint is a local command-line application published by hibuka-labs. This policy
covers the phimint application (installed from releases, Homebrew, Scoop, npm,
winget, or built from source) and the project website at
<https://hibuka-labs.github.io/phimint/>. It does not cover the model provider you
choose to connect to, or any other third-party service you invoke through phimint.

**In one paragraph.** Your settings, API key, sessions and history stay on your own
device at `~/.phimint/`. When you run phimint, the prompts and workspace context you
give it are sent over HTTPS to the model provider *you* configured, under *their*
privacy policy. hibuka-labs has no servers that receive, proxy or store your prompts,
credentials or data, and phimint carries no telemetry.

## 1. What phimint stores on your device

Everything phimint writes lives under `~/.phimint/` (on Windows `%USERPROFILE%\.phimint\`):

- `config.json` — your settings, including the `api_key` for your model provider and
  its `base_url`, in plain text, readable only by you.
- `sessions/<id>/` — session transcripts, tool output and diagnostics.
- `history/` — your prompt history for recall.
- `approvals.json` — the approvals you have granted.
- logs and caches written by the agent runtime.

These files are not synchronised to hibuka-labs or to any service it operates.

## 2. What phimint sends over the network

- **To your model provider.** The request phimint is working on — your prompt, the
  repository and workspace context it selected for that turn, tool results, and your
  API key as the provider's authentication header — goes directly over HTTPS to the
  endpoint configured in your `config.json` (Anthropic, OpenAI, DeepSeek, any
  OpenAI-compatible gateway, or a local model server). hibuka-labs does not receive,
  relay or store it. The provider's own privacy policy governs its processing and
  retention.
- **Update check.** An HTTPS request for the project's release metadata on GitHub
  (and any mirror you configured). It carries no personal data and no workspace
  content, and can be turned off in the `update` section of `config.json`.
- **Tools you invoke.** The web-fetch tool fetches the URL you gave it. No other
  network requests are made on your behalf.

## 3. Credentials

Your API key is stored only where you put it: `~/.phimint/config.json`, or supplied
for one run via `PHIMINT_API_KEY` / `--api-key` (used in memory, never written to
disk). It is sent only to the provider endpoint you configured. hibuka-labs never
receives or stores it; `phimint config show` prints it masked.

## 4. Retention and deletion

hibuka-labs operates no service that stores data about you, so there is nothing for
us to retain or delete on your behalf. You control local data completely:
`phimint uninstall` removes the binary and `~/.phimint/` (config including the API
key, sessions, history, approvals; pass `--keep-data` to keep it), or delete any of
those files yourself at any time. Data already sent to your model provider is
retained and deleted under that provider's policy.

## 5. Tracking and analytics

The phimint application contains no telemetry, no crash reporting and no usage
analytics. The website is a static site on GitHub Pages: no cookies, no tracking
scripts, no personal data collected. Any future aggregate analytics would be
cookieless and stated on the privacy page before it takes effect.

## 6. Changes and contact

Changes are published on the privacy page with a new effective date; the revision
history is in this repository's git history. Material changes are called out in the
release notes.

Questions: <phimint@hibuka.com> or
<https://github.com/hibuka-labs/phimint/issues>.