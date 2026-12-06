# sandbox

Run AI agents and untrusted apps in [Apple `container`](https://github.com/apple/container) micro-VMs.
Real API keys never enter the VM: a host-side proxy injects them per destination host.

- `crates/sandbox-config` – `sandbox.toml` schema (secrets are references only, so the file is shareable).
- `crates/sandbox-proxy` – deny-by-default allowlist, block rules (host/method/path), credential injection via local MITM CA.
- `crates/sandbox` – the `sandbox` CLI + TUI: `sandbox run -f sandbox.toml [--dry-run]`, `sandbox ls`, `sandbox stop NAME`, `sandbox tui`.

## Templates (prebuilt agent sandboxes)
`sandbox template list` / `sandbox template build all|<name>` build OCI images from `templates/<name>/` (pinned tool versions; build has host network, no secrets).
A sandbox file picks a template and the credentials *you* want that sandbox to have:
```toml
template = "pi"          # claude | pi | omp | paseo | openclaw | hermes | paperclip
name = "my-pi"
# + the contents of examples/credentials/openrouter.toml (or anthropic.toml, or your own [[credentials]])
```
Anything else in the file overrides the template (tables merge, `network.allow`/`credentials`/`repos` append, `command` replaces).

| template | runs | model/provider it is set up for |
|---|---|---|
| claude | Claude Code 2.1.337 | Anthropic (`examples/credentials/anthropic.toml`: `CLAUDE_CODE_OAUTH_TOKEN` via `claude setup-token`, or `ANTHROPIC_API_KEY`) |
| pi, omp, openclaw, hermes | pi 0.73.1, oh-my-pi 19.4.5, OpenClaw, Hermes Agent (official PyPI 0.19.0) | OpenRouter, model `openrouter/free` (`examples/credentials/openrouter.toml`) |
| paseo, paperclip | orchestrators; their worker is opencode on `openrouter/free`, no claude binary installed | OpenRouter |

**Templates never carry credentials or provider hosts** (a unit test enforces it): which secrets a sandbox may use is the sandbox file's choice.
A template without credentials selected simply gets 403 from the proxy when it calls a provider.

**Persistence:** `persist = ["/home/sandbox"]` maps `<data>/<name>/state/home_sandbox` into the guest as `HOME`, so every tool's dotfiles (sessions, auth, DBs, `~/.claude.json`) survive across runs. Template entrypoints seed defaults once, because the mount hides image files. State is keyed by the sandbox `name`: use distinct names for separate instances. `publish = ["3100:3100"]` forwards 127.0.0.1:3100 to the guest (done by `sandbox` itself, since `container run -p` doesn't forward on an `--internal` network).

## How it works
1. Repos in `[[repos]]` are cloned on the host (host git creds) into `<data>/<name>/repos` and mounted at `/work`.
2. `sandbox run` creates a per-sandbox `container network create --internal` network: no route to the internet, isolated from other sandboxes, but the host bridge address is reachable. The proxy binds that address, so it is the guest's only way out and the allowlist is enforced, not advisory.
3. The guest gets `HTTPS_PROXY` (with a random per-sandbox token), a CA bundle, and `placeholder_env` = `sandbox-placeholder`.
4. Order of checks: block rules → allowlist (else 403) → inject `credentials` for the matching host only.
   Only hosts with a credential or a method/path block rule are decrypted; others are plain CONNECT tunnels.
   Credentials are never sent over non-loopback plaintext http.

## Verified (container 1.7.1, macOS 26)
`scripts/e2e.sh` runs a real micro-VM and checks: guest sees only the placeholder, httpbin receives the real key, allowed host tunnels, unlisted host gets 403, a block rule gets 403, and a direct-socket bypass (no proxy) times out.

Also checked by hand in real VMs: `[[repos]]` clone on the host and mount at `/work/<repo>` (no tokens in `.git/config`); `npm view`/`npm i -g @anthropic-ai/claude-code` work through the proxy; `claude -p` reaches api.anthropic.com with the placeholder env var and the proxy's injected key; `sandbox ls`, `sandbox stop` and `sandbox tui` (list, live proxy log, `s` to stop) manage live sandboxes and leave no network or container behind.

## Template status (fake tokens, container 1.7.1)
`scripts/templates-e2e.sh`: for every template (given the credentials its sandbox file selected), only that provider's placeholder is in the guest, the other vendor's host is 403, state survives a second run, and the tool's request reaches its provider through the proxy (OpenRouter/Anthropic reject the fake key). Not confirmed without real tokens: an actual `openrouter/free` reply, Claude OAuth-token header handling, paseo/paperclip actually dispatching a worker run (paseo's provider discovery also wants npm/GitHub, which the template does not allow).

## Known limits
- The guest has no DNS, so programs must honour `HTTPS_PROXY`/`HTTP_PROXY` (curl, git, npm, pip, most SDKs do). Programs that ignore it simply can't connect. Verified with npm and Claude Code (see below).
- Proxy credentials in `HTTPS_PROXY=http://sandbox:<token>@…` are required, so other VMs can't use a sandbox's injected keys. Tools that ignore credentials in the proxy URL won't work.
- `network.attach` uses an existing network instead and can weaken egress isolation.
- Block-rule paths are matched case-insensitively after percent-decoding and dot/slash collapsing; prefix matching only.
- The MITM CA lives in `<data>/ca`; only the public cert goes into the guest.

## Test
`cargo test && cargo clippy --all-targets`; `scripts/e2e.sh` for the real-VM check; `cargo test -p sandbox-proxy -- --ignored` for real-TLS.

## Names instead of ports: `http://<name>.sandbox.svc/`

Each sandbox's network is its own `10.a.b.0/24` (a.b is a 16-bit hash of the sandbox name). `sandbox gateway serve`
runs a DNS answerer (UDP 127.0.0.1:5354, every `*.sandbox.svc` -> `::1`, plus 127.0.0.1 when the gateway also owns IPv4 :80) and a Host-header router on `[::]:80`
that forwards to the sandbox's first `publish` guest port. Loopback peers only.

```sh
sandbox gateway install        # once: launchd service (restarts on crash, starts at login) + /etc/resolver (admin dialog)
sandbox gateway serve          # only needed for manual runs; `sandbox gateway uninstall` removes the service
sandbox run -f sandbox.toml    # then: curl http://paperclip.sandbox.svc/
```

Limits: only the first `publish` port is routed; one upstream per TCP connection; a name collision on the 10.a.b hash makes `network create` fail.

## libsandbox (C API)

`crates/libsandbox` builds `libsandbox.dylib` / `libsandbox.a` and `include/sandbox.h`: every `sandbox` command as a C function
(`sandbox_run`, `sandbox_dry_run`, `sandbox_config_check`, `sandbox_ls` (JSON), `sandbox_stop`, `sandbox_log_tail`, `sandbox_template_list`, `sandbox_template_build`,
`sandbox_gateway_serve|install|uninstall`). The `sandbox` CLI and the library share one implementation (`crates/sandbox`, lib `sandbox_core`).
Errors: `int` functions return -1, `char*` functions NULL, and `sandbox_last_error()` says why; free returned strings with `sandbox_string_free`.
`scripts/c-smoke.sh` links a C program against it and runs a real sandbox (start, list, stop).
Limits: calls block (run, gateway_serve), so call them from a thread; the header is hand-written, keep it in step with `src/lib.rs`.

## Where files live

Everything is under `~/Library/Application Support/sandbox`: the CA, each sandbox's state, logs, cloned repos and persisted
homes, plus `gateway.log`. It is data, not config: the sandbox definition is the `sandbox.toml` you pass with `-f`. XDG variables
are ignored. Older `~/.sandbox` or `~/.local/share/sandbox` directories are moved there on first run.
