#!/bin/sh
# Runs claude, pi, omp, opencode, paseo and `npx skills add` inside one sandbox.
# A fake key is used host-side: Anthropic must answer "invalid x-api-key", which proves
# each tool's request left through the proxy; no agent ever sees the key itself.
set -e
cd "$(dirname "$0")/.."
cargo build -q
out=$(SANDBOX_FAKE_KEY=sk-ant-FAKE-test ./target/debug/sandbox run -f tests/agents/sandbox.toml 2>&1)
echo "$out" | grep -vE '^\[[0-9]'
echo "$out" | grep -q 'ENV ANTHROPIC_API_KEY=sandbox-placeholder'
for t in claude pi omp opencode paseo; do echo "$out" | grep -q "VERSION $t: [^ ]*[0-9]" ; done
echo "$out" | grep -A1 '== claude' | grep -q 'Invalid API key'
for t in pi omp; do echo "$out" | grep -A3 "== $t" | grep -q 'invalid x-api-key'; done
echo "$out" | grep -A8 '== opencode' | grep -q 'invalid x-api-key'
echo "$out" | grep -A1 '== paseo' | grep -q 'home:'
echo "$out" | grep -q 'SKILL FILE PRESENT'
echo "agents e2e OK"
