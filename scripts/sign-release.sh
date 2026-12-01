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

    # `-S` signs; `-s` writes the signature next to the file. The secret
    # key file needs no password here: it is read from a file, and the
    # interactive password prompt is answered with an empty line.
    if ! minisign -S -s -f -x "$archive" -K "$secret_key_file" < /dev/null > /dev/null 2>&1; then
        echo "error: minisign failed on $archive" >&2
        exit 1
    fi

    if [ ! -f "$archive.sig" ]; then
        echo "error: minisign produced no signature for $archive" >&2
        exit 1
    fi

    echo "signed $archive -> $archive.sig"
done