#!/bin/sh
set -e
# HOME is a persisted per-sandbox directory, so it hides image files: seed defaults once.
mkdir -p "$HOME"
if [ ! -e "$HOME/.sandbox-seeded" ]; then
  openclaw onboard --non-interactive --accept-risk --auth-choice openrouter-api-key \
    --openrouter-api-key "${OPENROUTER_API_KEY:-sandbox-placeholder}" \
    --skip-daemon --skip-channels --skip-skills --skip-health --skip-search >/dev/null
  touch "$HOME/.sandbox-seeded"
fi
cd "${SANDBOX_CWD:-/work}" 2>/dev/null || true
exec "$@"
