#!/usr/bin/env bash
# Build the release binary and land it in the local install slot.
#
# One slot, one way in: ~/.local/bin/phimint. The binary is REMOVED before it
# is copied — writing over a running phimint in place gets the copy SIGKILLed
# on macOS ("text file busy"). A session already running keeps the old binary
# in memory; restart it to pick this build up.
#
# Usage: bash scripts/install-local.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SLOT="${HOME}/.local/bin/phimint"

cd "$ROOT"
echo "==> cargo build --release"
cargo build --release

mkdir -p "$(dirname "$SLOT")"
rm -f "$SLOT"
cp target/release/phimint "$SLOT"
chmod +x "$SLOT"

echo "==> installed: $SLOT"
"$SLOT" --version

if pgrep -x phimint >/dev/null 2>&1; then
  echo "note: a phimint session is running the old binary; restart it to use this build."
fi
