#!/bin/sh
# Real micro-VM check: needs `container system start`, network, and the image pull.
set -e
cd "$(dirname "$0")/.."
cargo build -q
out=$(SANDBOX_REAL_KEY=REAL-SECRET-123 ./target/debug/sandbox run -f tests/e2e/sandbox.toml 2>&1)
echo "$out" | grep -E '^(KEY_IN_GUEST|INJECT|TUNNEL|DENIED|BLOCKRULE|BYPASS)'
echo "$out" | grep -q 'KEY_IN_GUEST=sandbox-placeholder'
echo "$out" | grep -q 'INJECT: "X-Api-Key": "REAL-SECRET-123"'
echo "$out" | grep -q 'TUNNEL: 200'
echo "$out" | grep -q 'DENIED: curl: (7) CONNECT tunnel failed, response 403'
echo "$out" | grep -q 'BLOCKRULE: 403'
echo "$out" | grep -q 'BYPASS: curl: (28)'
echo "e2e OK"
