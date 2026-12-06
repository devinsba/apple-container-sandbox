#!/bin/sh
# Real micro-VM check of every template with FAKE tokens (routing/isolation/persistence, not model replies).
# Needs: `sandbox template build all` done, network. Host has BOTH tokens set so leaks would show.
set -u
cd "$(dirname "$0")/.."
cargo build -q
D="$HOME/Library/Application Support/sandbox"
T=$(mktemp -d); fail=0
export ANTHROPIC_API_KEY=sk-ant-FAKE OPENROUTER_API_KEY=sk-or-FAKE CLAUDE_CODE_OAUTH_TOKEN=
unset CLAUDE_CODE_OAUTH_TOKEN
check() { if echo "$OUT" | grep -qE "$2"; then echo "  ok   $1"; else echo "  FAIL $1 (want /$2/)"; fail=1; fi; }
run() { # template tool-cmd expect-regex other-host
  template=$1; name=e2e-$1; rm -rf "$D/$name"
  cat > $T/$template.toml <<EOF
template = "$template"
name = "$name"
command = ["sh", "-c", '''
env | grep -E 'OPENROUTER|ANTHROPIC|CLAUDE' | sed 's/^/ENV /'
[ -f \$HOME/marker ] && echo "MARKER=\$(cat \$HOME/marker)"; echo persisted > \$HOME/marker
curl -sS -m10 -o /dev/null https://$4 2>&1 | grep -o 'response 403' | sed 's/^/CROSS /'
$2
''']
EOF
  # the user picks credentials per sandbox: claude gets Anthropic, every other template OpenRouter
  if [ "$template" = claude ]; then cat examples/credentials/anthropic.toml; else cat examples/credentials/openrouter.toml; fi >> $T/$template.toml
  echo "== $template"
  OUT=$(./target/debug/sandbox run -f $T/$template.toml 2>&1 | grep -v '^\[[0-9]')   # run 1
  OUT=$(./target/debug/sandbox run -f $T/$template.toml 2>&1 | grep -v '^\[[0-9]')   # run 2 sees run 1's state
  if [ "$template" = claude ]; then
    check "only its own placeholder" '^ENV ANTHROPIC_API_KEY=sandbox-placeholder'; ! echo "$OUT" | grep -q 'ENV OPENROUTER' || { echo "  FAIL openrouter leaked"; fail=1; }
    grep -q 'host=api.anthropic.com .*allowed=true' "$D/$name/events.log" && echo "  ok   anthropic allowed in log" || { echo "  FAIL anthropic not in log"; fail=1; }
  else
    check "only its own placeholder" '^ENV OPENROUTER_API_KEY=sandbox-placeholder'; ! echo "$OUT" | grep -qE 'ENV (ANTHROPIC|CLAUDE)' || { echo "  FAIL claude token leaked"; fail=1; }
    if [ "${5:-}" = orchestrator ]; then # the daemon alone makes no model call
      ! grep -q 'host=[a-z.]*anthropic[a-z.]* .*allowed=true' "$D/$name/events.log" && echo "  ok   no allowed anthropic traffic" || { echo "  FAIL anthropic traffic"; fail=1; }
    else
      grep -q 'host=openrouter.ai .*allowed=true' "$D/$name/events.log" && echo "  ok   openrouter allowed in log" || { echo "  FAIL openrouter not in log"; fail=1; }
    fi
  fi
  check "other vendor's host denied" '^CROSS response 403'
  check "state persisted across runs" '^MARKER=persisted'
  check "tool answered via proxy" "$3"
}
run claude   'timeout 60 claude -p hi 2>&1 | tail -1' 'Invalid API key' openrouter.ai
run pi       'timeout 60 pi -p hi 2>&1 | tail -1' 'Missing Authentication' api.anthropic.com
run omp      'timeout 60 omp -p hi 2>&1 | tail -1' 'Missing Authentication' api.anthropic.com
run hermes   'timeout 90 hermes chat -Q --provider openrouter -m openrouter/free -q hi 2>&1 | tail -1' 'Missing Authentication' api.anthropic.com
run openclaw 'timeout 90 openclaw agent --local -m hi --model openrouter/openrouter/free 2>&1 | tail -1' 'authentication failed' api.anthropic.com
run paseo    '(paseo daemon run >/dev/null 2>&1 &); sleep 15; paseo daemon status 2>&1 | grep "^pid:" | sed "s/^/DAEMON /"' 'DAEMON pid: [0-9]+' api.anthropic.com orchestrator
# paperclip: web UI must answer on the host's loopback via the published port, and onboarding must persist.
echo "== paperclip"; rm -rf "$D/e2e-paperclip"
{ printf 'template = "paperclip"\nname = "e2e-paperclip"\n'; cat examples/credentials/openrouter.toml; } > $T/pc.toml
./target/debug/sandbox run -f $T/pc.toml >/dev/null 2>&1 &
code=000; for i in $(seq 1 30); do sleep 5; code=$(curl -s -m3 -o /dev/null -w '%{http_code}' http://127.0.0.1:3100/api/health); [ "$code" = 200 ] && break; done
[ "$code" = 200 ] && echo "  ok   UI health on 127.0.0.1:3100" || { echo "  FAIL UI health ($code)"; fail=1; }
./target/debug/sandbox stop e2e-paperclip; sleep 8
[ -f "$D/e2e-paperclip/state/home_sandbox/.paperclip/instances/default/config.json" ] && echo "  ok   config persisted on host" || { echo "  FAIL no persisted config"; fail=1; }
! grep -q 'host=[a-z.]*anthropic[a-z.]* .*allowed=true' "$D/e2e-paperclip/events.log" && echo "  ok   no allowed anthropic traffic" || { echo "  FAIL anthropic traffic"; fail=1; }
rm -rf $T
[ $fail = 0 ] && echo "templates e2e OK" || { echo "templates e2e FAILED"; exit 1; }
