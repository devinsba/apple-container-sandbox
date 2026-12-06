#!/bin/sh
set -e
# HOME is a persisted per-sandbox directory, so it hides image files: seed defaults once.
mkdir -p "$HOME"
if [ ! -e "$HOME/.sandbox-seeded" ]; then
  mkdir -p "$HOME/.config/opencode"
  echo "{\"model\":\"openrouter/openrouter/free\"}" > "$HOME/.config/opencode/opencode.json"
  touch "$HOME/.sandbox-seeded"
fi
cd "${SANDBOX_CWD:-/work}" 2>/dev/null || true
exec "$@"
