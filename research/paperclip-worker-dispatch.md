# Paperclip worker dispatch (opencode on OpenRouter) inside a Sandbox

Ticket: devinsba/apple-container-sandbox#4. Research only; no code changed. Researched 2026-12-06.
Versions pinned by the template (`apple-container-sandbox-templates/paperclip/Dockerfile`): `paperclipai@2026.1202.0`, `opencode-ai@1.19.6`.
Source read: `paperclipai/paperclip` tag `v2026.1202.0` (adapter files from `master`), `sst/opencode` tag `v1.19.6`.

Legend: **[confirmed]** read in source/docs; **[inferred]** follows from source but not run; **[unknown]** not determined.

## Bottom line

The current `examples/templates/paperclip.toml` probably does not let a worker run complete. Two likely gaps: (1) the agent's callback URL to the Paperclip API, and (2) the hosts list is both over- and under-inclusive. Nothing here was run in a real VM; the real-token check at the end is still needed.

## 1. How a run is dispatched

- Paperclip wakes an agent (schedule, assignment, mention, manual invoke); the adapter spawns the runtime, which calls back to the Paperclip API at `PAPERCLIP_API_URL` using a short-lived `PAPERCLIP_API_KEY` JWT. [confirmed] `docs/guides/agent-developer/how-agents-work.md` @v2026.1202.0
- The worker is an agent with adapter type `opencode_local`. It needs an explicit `adapterConfig.model` in `provider/model` form, e.g. `openrouter/openrouter/free` (opencode prefix `openrouter/`, then the full OpenRouter id). A run with no model fails. [confirmed] https://docs.paperclip.ing/reference/adapters/opencode/ , `docs/guides/board-operator/managing-agents.md`, https://opencode.ai/docs/providers/
- The template ships no agent; someone must create one in the UI after first start. The UI "Test Environment" button runs a hello probe (`opencode run --format json --model <m>`, stdin "Respond with hello.", 60 s) that exercises the whole OpenRouter path, so it is a good pre-flight. [confirmed] `packages/adapters/opencode-local/src/server/test.ts`
- Which heartbeat/wake settings must be on for unattended dispatch: not stated in the pages read (managing-agents lists interval, cooldown, max concurrent runs, wake triggers). [unknown]

## 2. Runner choice

- New opencode agents default to "Paperclip Runner" on macOS and Linux x64/ARM64 with glibc >= 2.39, except **Linux ARM64 stays on the Legacy runner**. Apple `container` guests are arm64 Linux, so the agent should use the Legacy adapter, which spawns `opencode run --format json [--session ..] --model <m> --dir <cwd>` as a child of the Paperclip server, prompt on stdin. No extra daemon or port. [confirmed] https://docs.paperclip.ing/reference/adapters/overview/ , `execute.ts`
- The Runner daemon (`paperclip-runnerd`) listens on 43127 only when a sandbox provider starts it in listener mode; not applicable. [confirmed] https://docs.paperclip.ing/reference/adapters/paperclip-runner/
- `command`/`extraArgs`/`variant` are Legacy-only (they fail on the Runner with `agent_runner_config_incompatible`), so usable on arm64. [confirmed] opencode adapter page.

## 3. Hosts the worker needs

All egress goes through the host proxy, so each host must be in `[network] allow`.

| Host | Why | Status |
|---|---|---|
| `openrouter.ai` | inference; opencode's docs say OpenRouter uses its own native catalog | needed, already allowed; credential injected here |
| `models.opencode.ai` | opencode 1.19.6 fetches its catalog from `${OPENCODE_MODELS_URL or "https://models.opencode.ai"}/api.json` (10 s timeout, 2 retries, 5 min cache TTL, hourly refresh) | covered by `*.opencode.ai` [confirmed] `packages/core/src/models-dev.ts` @v1.19.6 |
| `models.dev` | not the default catalog host in 1.19.6; likely unnecessary unless an older opencode is pinned | [inferred] |
| `registry.npmjs.org` | opencode's version check queries `NpmConfig.registry/opencode-ai/<tag>`; not shown to run on `opencode run` | [unknown]. Prefer `OPENCODE_DISABLE_AUTOUPDATE=true` (flag exists in `flag.ts`) over allowing npm |
| `opencode.ai` | only `upgrade` (install script) | not needed |

Failure modes: with no cached or bundled catalog and a blocked catalog host, the provider list is empty. Paperclip's model probe is best-effort (timeout, non-zero exit or empty list logs a warning and proceeds), but the real run then fails with a model-not-found error. `OPENCODE_ALLOW_ALL_MODELS=true` skips the availability probe (still enforces `provider/model`). [confirmed] `models.ts`, `test.ts`, adapter docs.

## 4. Credentials and env

- opencode reads `OPENROUTER_API_KEY` from env. The existing `[[credentials]]` with `placeholder_env = "OPENROUTER_API_KEY"` puts the placeholder in the guest and the proxy swaps the `Authorization` header on `openrouter.ai`. This needs opencode to inherit the server's env. The hello probe merges `process.env`; the run path builds `env: preparedRuntimeConfig.env` and the portion I read does not show a `process.env` merge. [inferred yes, unconfirmed]. Fallback: put the placeholder in the agent's `adapterConfig.env` (never the real key).
- The sandbox already sets `HTTP(S)_PROXY`, `NO_PROXY=localhost,127.0.0.1`, `NODE_EXTRA_CA_CERTS=/etc/sandbox/ca.crt`, `SSL_CERT_FILE` (`crates/sandbox/src/run.rs` ~lines 100-107). opencode documents `HTTP_PROXY`/`HTTPS_PROXY` (localhost, 127.0.0.1, ::1 auto-excluded) and `NODE_EXTRA_CA_CERTS`, and says proxy credentials need percent-encoding. https://opencode.ai/docs/network/ . Whether the Bun-based opencode tunnels TLS through `http://sandbox:<token>@host:port` was not verified. [unknown]
- The adapter always sets `OPENCODE_DISABLE_PROJECT_CONFIG=true`, writes a temp `paperclip-opencode-config-*/opencode/opencode.json` and points `XDG_CONFIG_HOME` at it (it copies `~/.config/opencode` in rather than using it live). It includes an empty `openrouter` provider, registers the configured model in the provider's `models` map, and sets `permission: "allow"` by default. [confirmed] `runtime-config.ts`
- `PAPERCLIP_OPENCODE_SMALL_MODEL` pins the auxiliary "small model" (session titles); the docs warn helper calls to an unserved model can abort the run. Set it to an OpenRouter model if the default small model could resolve to another (blocked) provider. [confirmed docs; risk inferred]

## 5. Ports and the agent callback URL (likely blocker)

- Server `PORT` default 3100, `HOST` default 127.0.0.1; the template onboards with `--bind lan`. [confirmed] `docs/deploy/environment-variables.md`
- `PAPERCLIP_API_URL`: preserved if set externally; otherwise derived by `choosePrimaryRuntimeApiUrl`: a loopback bind host wins, else the **first allowed hostname** (`http://<hostname>:<port>`), else `http://localhost:<port>`. With `PAPERCLIP_ALLOWED_HOSTNAMES=paperclip.sandbox.svc` and a LAN bind, the agent gets `http://paperclip.sandbox.svc:3100`. [confirmed] `server/src/index.ts`, `server/src/runtime-api.ts` @v2026.1202.0 (that `start.sh`'s `allowed-hostname` call lands in `config.allowedHostnames` is [inferred])
- In the guest that name does not resolve (no DNS), so the client goes to the proxy; `paperclip.sandbox.svc` is not in `allow` (403), and even if allowed the gateway routes only its port 80 to the first published port, not 3100. [inferred from README gateway notes]
- Suggested fix to test: set `PAPERCLIP_API_URL = "http://127.0.0.1:3100"` in the sandbox `[env]` (bypasses the proxy via `NO_PROXY`). Set it on the sandbox, not the agent: `PAPERCLIP_*` keys in agent config env are reserved. [confirmed the server honours it; [unknown] whether loopback is accepted in authenticated/private mode]
- No other inbound port is needed besides the published 3100. Outbound is proxy-only.

## 6. Persisted state (`persist = ["/home/sandbox"]`)

- `~/.paperclip/instances/default/` (`PAPERCLIP_HOME` default `~/.paperclip`, instance `default`): `config.json` (start.sh's first-run marker), embedded Postgres data, `secrets/master.key`, local file storage, workspaces. DB and master key must persist or agents and secrets are lost. [env defaults confirmed; subdirectory layout inferred]
- opencode: XDG defaults `~/.local/share/opencode` (sessions; `--session` resume only if cwd matches) and `~/.cache/opencode/models.json` (catalog cache, so cold starts survive a blocked catalog host). [inferred from XDG convention and `models-dev.ts`]
- Nothing needs `/work`; `cwd` in adapter config is deprecated in favour of the project workspace. [confirmed docs]

## 7. Open uncertainties and a minimal real-token check

1. Does the Legacy run path inherit the server's `process.env` (placeholder and `HTTPS_PROXY` reach opencode)?
2. Does opencode tunnel HTTPS through the userinfo proxy URL and trust `NODE_EXTRA_CA_CERTS`?
3. Does the `PAPERCLIP_API_URL=http://127.0.0.1:3100` override work, and is it the only blocker?
4. Does `opencode run` hit npm, or any host besides `openrouter.ai` and `models.opencode.ai`?
5. Heartbeat/wake settings needed for unattended dispatch.

Check: run with a real `OPENROUTER_API_KEY`, add `OPENCODE_DISABLE_AUTOUPDATE=true` and `PAPERCLIP_API_URL`, create an `opencode_local` agent with `openrouter/openrouter/free`, click "Test Environment", assign a trivial task, then read the proxy log for 403s to find missing hosts.

## Sources

- Paperclip docs: https://docs.paperclip.ing/reference/adapters/overview/ , /opencode/ , /paperclip-runner/ , /troubleshooting/ , https://docs.paperclip.ing/reference/deploy/deployment-modes/
- Paperclip source (github.com/paperclipai/paperclip): `packages/adapters/opencode-local/src/server/{execute,models,runtime-config,test}.ts` (master); `docs/deploy/environment-variables.md`, `docs/guides/agent-developer/how-agents-work.md`, `docs/guides/board-operator/managing-agents.md`, `server/src/index.ts`, `server/src/runtime-api.ts` (tag v2026.1202.0)
- opencode: https://opencode.ai/docs/providers/ , /network/ , /config/ ; source (github.com/sst/opencode) tag v1.19.6 `packages/core/src/flag/flag.ts`, `packages/core/src/models-dev.ts`, `packages/opencode/src/installation/index.ts`
- Repo: `examples/templates/paperclip.toml`, `crates/sandbox/src/run.rs`, README "Template status" and gateway sections; templates repo `paperclip/{Dockerfile,start.sh}`.
- Caveat: pages were read through a summarising fetcher, so quotes are paraphrased. Re-verify load-bearing claims (section 5 especially) against raw source before acting.
