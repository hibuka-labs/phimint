#!/usr/bin/env bash
# Sign the release archives with minisign.
#
# The updater (`phimint update`) verifies each artifact's minisign signature
# against the public key embedded in the binary — the same key as
# `minisign.pub` at the repository root. A mirror can serve any manifest it
# likes; the signature is what says the artifact came from the release key.
#
# The secret key never lives in the repository. It comes from the
# environment:
#
#   MINISIGN_SECRET_KEY   the secret key file's contents (base64, one line)
#                         or MINISIGN_SECRET_KEY_FILE — a path to the file
#
# Usage:
#   scripts/sign-release.sh <archive> [<archive> ...]
#
# Writes `<archive>.sig` next to each archive — the file
# `scripts/gen-manifest.py` reads to fill the manifest's `signature` field.
#
# Requires the `minisign` binary (https://jedisct1.github.io/minisign/).

set -euo pipefail

if [ "$#" -eq 0 ]; then
    echo "usage: $0 <archive> [<archive> ...]" >&2
    exit 2
fi

if ! command -v minisign >/dev/null 2>&1; then
    echo "error: the 'minisign' binary is not on PATH" >&2
    echo "  install it: https://jedisct1.github.io/minisign/" >&2
    exit 1
fi

# The secret key: from a file, or from the environment as the base64 line.
secret_key_file=""
if [ -n "${MINISIGN_SECRET_KEY_FILE:-}" ]; then
    secret_key_file="$(mktemp)"
    trap 'rm -f "$secret_key_file"' EXIT
    cat "$MINISIGN_SECRET_KEY_FILE" > "$secret_key_file"
elif [ -n "${MINISIGN_SECRET_KEY:-}" ]; then
    secret_key_file="$(mktemp)"
    trap 'rm -f "$secret_key_file"' EXIT
    printf '%s\n' "$MINISIGN_SECRET_KEY" > "$secret_key_file"
else
    echo "error: set MINISIGN_SECRET_KEY or MINISIGN_SECRET_KEY_FILE" >&2
    echo "  (the secret key is release credentials — it never lives in the repo)" >&2
    exit 1
fi

for archive in "$@"; do
    if [ ! -f "$archive" ]; then
        echo "error: no such archive: $archive" >&2
        exit 1
    fi

    # `-S` signs, `-m` names the file, `-x` names the signature file.
    # `-W` reads the secret key without a password prompt: the key file is
    # the credential, and a password prompt in CI would hang the release.
    # The default signature file is `<file>.minisig`; the manifest reads
    # `<file>.sig`, so `-x` names it explicitly.
    #
    # The trusted comment's fields are separated by a real TAB. The global
    # signature covers those bytes exactly, so a literal backslash-t would
    # produce a signature no verifier could match.
    trusted="timestamp:$(date +%s)$(printf '\t')file:$(basename "$archive")$(printf '\t')hashed"
    if ! minisign -S -W -s "$secret_key_file" \
        -m "$archive" -x "$archive.sig" -t "$trusted" \
        >/dev/null 2>&1
    then
        echo "error: minisign failed on $archive" >&2
        exit 1
    fi

    if [ ! -f "$archive.sig" ]; then
        echo "error: minisign produced no signature for $archive" >&2
        exit 1
    fi

    echo "signed $archive -> $archive.sig"
done