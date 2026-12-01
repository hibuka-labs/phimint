# Security Policy

## Reporting a vulnerability

If you discover a security vulnerability in phimint, please **do not** open a public issue.

Instead, email the maintainer at phiagent@hibuka.com with:

- A description of the vulnerability
- Steps to reproduce
- Affected versions
- Any suggested fixes (if available)

You will receive a response within 48 hours. The issue will be addressed as quickly as possible, and a fix will be released via a patch version.

## Scope

Security concerns include but are not limited to:

- Command injection in shell tool execution
- Path traversal in file operations
- Credential leakage (API keys from `~/.phimint/config.json`, session tokens)
- Update-manifest tampering (manifest / release artifact verification)
- Session-log disclosure (logs under `~/.phimint/sessions/` may contain source code)

Local data is created owner-only: the `~/.phimint/` directory (0700) and the
files inside it, such as the composer input history (0600).

## Release signatures

Every release artifact is signed with [minisign](https://jedisct1.github.io/minisign/).
The public half of the release key is embedded in the binary
(`src/update/signature.rs`) and mirrored in `minisign.pub` at the repository
root; the secret half lives only in release credentials (never in the
repository) and signs every artifact. See `docs/RELEASING.md`.

`phimint update` verifies each artifact's signature **before** it replaces the
binary, and fails closed: a missing, malformed, or mismatched signature stops
the update and leaves the running binary alone.

The SHA-256 in the manifest protects the download against corruption. The
signature protects it against a compromised source — the updater falls back to
a second mirror automatically, and a checksum that arrives in the same
manifest proves nothing about who published the artifact.

Verifying a release by hand:

```bash
minisign -V -p minisign.pub -x phimint-<version>-<os>-<arch>.tar.gz.sig \
  phimint-<version>-<os>-<arch>.tar.gz
```

## Supported versions

| Version | Supported |
|---------|-----------|
| 0.1.x   | ✅ |

Only the latest released version receives security patches.
