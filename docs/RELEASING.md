# Releasing phimint

Release artifacts are signed with [minisign](https://jedisct1.github.io/minisign/).
`phimint update` verifies each artifact's signature against the public key
embedded in the binary, and fails closed — a missing or wrong signature stops
the update and leaves the running binary alone.

## The two halves of the key

| Half | Where it lives | In the repo? |
|---|---|---|
| **Public** | `src/update/signature.rs` (`PUBLIC_KEY`) and `minisign.pub` | Yes — public is the point |
| **Secret** | The release owner's machine, `~/.config/phimint-release/minisign.key` | **Never** |

The secret half is a release credential. It signs the artifacts; anyone
holding it can produce a "signed" phimint, and `phimint update` will believe
it. Treat it like the API keys in `~/.phimint/` — owner-only, backed up
somewhere safe, never committed.

The public half must match the secret half. A test
(`the_embedded_key_matches_the_repository_key_file`) fails the build if
`minisign.pub` and the embedded constant ever disagree.

## Moving to a new machine

Copy `minisign.key` (and `minisign.pub`, for convenience) to the new machine.
The public half in the repository travels with `git` — nothing to do there.

**Back up the secret key.** Losing it means you cannot publish again.
Rotating it is worse than losing it: every already-released phimint carries
the old public key, so after a rotation those users can never update. A
rotation is a one-way door.

## First-time setup

```bash
brew install minisign
minisign -G -W
# → ~/.minisign/minisign.key  (secret)  and  ./minisign.pub  (public)
mkdir -p ~/.config/phimint-release
mv ~/.minisign/minisign.key ~/.config/phimint-release/
chmod 600 ~/.config/phimint-release/minisign.key
```

The key is stored WITHOUT a password, so the CI release needs one secret
and not two. The GitHub secret is encrypted and readable only by the
workflow; on disk the key file is owner-only (0600). If you would rather
have the password on the key itself, run `minisign -C -s <key>` — but then
CI needs a second secret for the password, and the two must match.

Then copy the public key into two places in the repository:

1. `minisign.pub` at the repository root
2. the `PUBLIC_KEY` constant in `src/update/signature.rs`

## The release pipeline

The tag push (`v*`) drives `.github/workflows/release.yml`:

1. **build** — one job per platform, archives the binary
2. **publish** — installs minisign, signs each archive, generates the
   manifests, creates the GitHub Release

Signing happens in the publish job, before the manifests are generated —
`gen-manifest.py` reads the `<archive>.sig` files into the manifest's
`signature` field, so a signed artifact and a signed manifest are the same
step.

### The GitHub secret

The workflow reads the secret key from the repository secret
`MINISIGN_SECRET_KEY`. Its value is the **contents of `minisign.key`** (the
whole file, both lines — the comment line and the base64 line):

```
untrusted comment: minisign secret key
RWQf...==
```

Set it with:

```bash
gh secret set MINISIGN_SECRET_KEY < ~/.config/phimint-release/minisign.key
```

Without the secret the release **fails** — deliberately. Publishing an
unsigned release would be worse than publishing nothing: the updater
refuses an artifact with no signature, so every user who tried to upgrade
would hit a wall with no way past it. The workflow errors out instead of
shipping that.

So: **every release from here on must be signed.** The switch is one-way.

## Signing by hand

```bash
scripts/sign-release.sh dist/phimint-0.15.0-linux-x86_64.tar.gz
```

It reads the key from `MINISIGN_SECRET_KEY_FILE` (a path) or
`MINISIGN_SECRET_KEY` (the contents), and writes `<archive>.sig`.

## Verifying a release by hand

```bash
minisign -V -p minisign.pub -x phimint-0.15.0-linux-x86_64.tar.gz.sig \
  phimint-0.15.0-linux-x86_64.tar.gz
```

## The manifest field

```json
"platforms": {
  "linux-x86_64": {
    "signature": "untrusted comment: signature from minisign secret key\nRWQf...\ntrusted comment: ...\n...",
    "url": "https://github.com/hibuka-labs/phimint/releases/download/v0.15.0/phimint-0.15.0-linux-x86_64.tar.gz",
    "sha256": "..."
  }
}
```

The `signature` is the minisign signature text, newlines included. The
`sha256` is the corruption check; the `signature` is the authenticity check.
A mirror can serve any manifest it likes — the signature is what the
updater checks against a key it got from the binary, not from the network.