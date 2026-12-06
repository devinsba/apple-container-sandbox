# Paseo daemon and desktop app connectivity into a Sandbox

Ticket: devinsba/apple-container-sandbox#3. Planning only; no code changed.

Sources (all first-party):
- Docs: <https://paseo.sh/docs/connectivity>, `/docs/security`, `/docs/configuration`, `/docs/docker` (fetched 2026-12-06).
- Source: `getpaseo/paseo` at commit `3e9058ad72c83820fa9d2976781c0a935eacf36d` (shallow clone of default branch, same day). Paths below are relative to that repo.
- This repo: `examples/templates/paseo.toml`, `README.md`, `crates/sandbox/src/{run,gateway}.rs`; templates repo `paseo/Dockerfile` and `entrypoint.sh`.

## 1. How the desktop app reaches a daemon: both direct and relay (plus SSH)

A host entry in the app is a `HostTarget` (`packages/protocol/src/host-target.ts`). Accepted forms: `host:port`, `ws(s)://`, `tcp://`, `unix://`, `pipe://`, `ssh://`, or a pairing URL (`relay://...` / `#connect=...`).

| Path | Mechanism | Needs from the Sandbox |
|---|---|---|
| Direct TCP | App opens `ws(s)://host:port/ws` to the daemon (`daemon-endpoints.ts`). Password (if set) goes in the connection (`tcp://host:port?password=...`). | A reachable address on the daemon's listener: `publish` or Gateway. |
| Relay | Daemon dials **out** to `relay.paseo.sh:443` (`DEFAULT_RELAY_ENDPOINT`), as `wss://relay.paseo.sh/ws?serverId=...&role=server&v=2`. The app dials the same relay as `role=client`. End-to-end encrypted (Noise NK; the relay is treated as untrusted) per `/docs/security`. No inbound port. | Allowlist `relay.paseo.sh` only. Nothing published. |
| SSH | App/CLI runs local OpenSSH to an already running daemon, expecting it at `127.0.0.1:6767` on the remote (`?daemonPort=` overrides). | Not applicable: the Sandbox has no sshd and no route for it. |
| Unix socket / pipe | Local CLI only. | Not applicable. |

The desktop app also bundles its own local daemon; connecting to the Sandbox is a "remote host" entry.

Relay is opt-in. Docs: new homes write `daemon.relay.enabled = false` and Paseo asks before enabling (`/docs/configuration`). The config resolver falls back to the persisted value (`config.ts` `resolveRelayConfig`). `PASEO_RELAY_ENABLED=true|false` overrides it for foreground launches (`paseo daemon run` counts). Pairing: `paseo daemon pair` (or Desktop: Settings, host, Devices, Relay, Enable) prints a QR code and link of the form `https://app.paseo.sh/#connect=...`. The link carries the daemon public key in the URL fragment (`pairing-offer.ts`).

Security note (docs): the pairing link is a trust anchor; treat it like a password. Under this repo's model a Sandbox's `HOME` is persisted, so the daemon key and server id persist across runs, and so do pairings.

## 2. What the daemon calls out to

All outbound traffic from a Sandbox must go through the Proxy. Findings:

- **Proxy support is built in.** `packages/server/src/server/network/index.ts` reads `HTTP_PROXY`/`HTTPS_PROXY`/`NO_PROXY` (and lowercase), installs an undici `EnvHttpProxyAgent` globally, and `relay-transport.ts` creates its WebSocket with `agent: webSocketProxyAgent(url)` (an `HttpsProxyAgent`). So the relay WebSocket should go through the Sandbox's `HTTPS_PROXY` as a CONNECT tunnel. (Source reading only; not run end to end.) Loopback is always bypassed, so local daemon/agent traffic is unaffected.
- **Relay:** `relay.paseo.sh:443` (only if enabled). Plain CONNECT tunnel; the Proxy has no reason to MITM it (no Credential, no Block rule). The relay is Noise-encrypted inside TLS, so MITM would be pointless.
- **Pairing page:** `app.paseo.sh` is the web app the pairing link points at. The daemon only builds the URL; the user opens it on their own device. It need not be on the Allowlist.
- **No telemetry, no account** (`/docs/security`).
- **Provider version checks** (`agent/providers/release-check.ts` and callers): Claude Code `downloads.claude.ai`; Codex `api.github.com/repos/openai/codex/releases/latest`; Pi `pi.dev/api/latest-version`; Homebrew `formulae.brew.sh` (only for cask installs). These are best-effort update checks; failure (403 from the Proxy) should only suppress an update notice. Not verified.
- **GitHub:** the daemon shells out to the `gh` CLI (`services/github-service.ts`, `binary: "gh"`) for PR/status features. `gh` talks to `api.github.com` and needs its own token. The paseo template installs no `gh`, so this feature is simply absent. Repos are cloned on the host (`[[repos]]`), not by the daemon.
- **npm:** only the plugin installer (`plugins/managed-source/npm.ts`, `npm:pkg` sources) runs `npm`, so `registry.npmjs.org` is needed only if the user installs npm-sourced plugins. The CLI/opencode are baked into the image (`npm i -g` at build time), so there is no runtime npm requirement. Also `github.com` for git-sourced plugins (`managed-source.ts`).
- **Push notifications:** `exp.host/--/api/v2/push/send` (`push/push-service.ts`), used only when a phone registered a push token.
- **Speech/voice:** optional; `OPENAI_*_BASE_URL` etc. (`/docs/configuration`). Off by default; skip.
- **Provider discovery / models:** the worker agent (opencode here) does its own discovery. `models.dev` and `*.opencode.ai` are already in the example's Allowlist, plus `openrouter.ai` with a Credential. Paseo itself does not store or transmit provider API keys (`/docs/security`); each provider CLI handles its own.

Minimum Allowlist for a relay-connected, opencode-on-OpenRouter daemon: the existing three entries plus `relay.paseo.sh`. For a direct-only daemon: no additions.

## 3. Direct connection details and what the current template gets wrong for it

Defaults (docs `/docs/security`, `config.ts`): the daemon listens on `127.0.0.1:6767` (`DEFAULT_PORT = 6767`). `publish` here forwards `127.0.0.1:HOST` to `guest-ip:GUEST` (`crates/sandbox/src/run.rs`, `forward_ports`), so a daemon bound to the guest's loopback is **unreachable** through `publish` and the Gateway. To use the direct path the daemon must listen on an address the guest IP answers on:

1. **Listen address.** Set `PASEO_LISTEN=0.0.0.0:6767` (or `--listen`); `daemon.listen` takes a comma list; the first is the main listener and changing it needs a restart (`/docs/configuration`). The Docker page does the same: "inside the container, the daemon listens on 0.0.0.0:6767". The Sandbox network is `--internal` and per-Sandbox, so binding all interfaces exposes it only to the host bridge, not the internet. The docs still warn against `0.0.0.0`; mitigate with a password.
2. **Password.** `PASEO_PASSWORD` (plaintext env, hashed at startup; `/docs/configuration`). Required in practice: any process on the host bridge could otherwise reach the daemon. It is a host secret, so it should be a Credential-style reference or a plain env reference; the guest would only see it as an env value. Open: this repo's secrets model injects at the Proxy for HTTP headers, which does not apply here (the guest needs the value itself to hash). The ticket should decide whether a `[env]` literal or a placeholder is acceptable. `/api/health` is exempt from the password.
3. **Host header allowlist.** `daemon.hostnames` default `[]` allows `localhost`, `*.localhost` and any IP (`/docs/security`). Via `publish` the Host is `127.0.0.1:PORT`: allowed. Via the Gateway the Host is `paseo.sandbox.svc`: the daemon answers `403 Host not allowed` (`websocket-server.ts` ~1225) unless `PASEO_HOSTNAMES=paseo.sandbox.svc` (or `.sandbox.svc`) is set. Whether the Gateway forwards the original Host header unchanged is something to check in `gateway.rs`; it routes by Host so it presumably does.
4. **Origin/CORS.** WebSocket upgrades with an `Origin` header must match `cors.allowedOrigins`, the fixed list (`paseo://app` for the packaged desktop app, `http://localhost:PORT`, `http://127.0.0.1:PORT`, `http://<listen host>:PORT`) or be same-origin (`bootstrap.ts` ~832, `websocket-server.ts` `isDaemonOriginAllowed`). The desktop app (`paseo://app`) therefore passes with no config. A browser at `https://app.paseo.sh` connecting directly to `http://127.0.0.1:...` would need `PASEO_CORS_ORIGINS`-style config (exact env var name not confirmed; the docs say CORS origins are config-reloadable but do not name the key on the page I could read). Mixed content also blocks `https` pages talking to `ws://`, so the web app effectively needs the relay.
5. **Web UI.** `features.webUi.enabled` / `PASEO_WEB_UI_ENABLED` serves the web client from the daemon origin; the Docker image does this on 6767. With `publish = ["6767:6767"]` and the Gateway, that gives a browser UI at `http://paseo.sandbox.svc` with no relay.

## 4. Implications for `publish`, the Gateway and the Allowlist

- **One port is enough.** The daemon serves HTTP, WebSocket and the optional web UI on a single port (6767). The Gateway's "first published port only" limit is not a problem for Paseo. Keep that port first if more are ever added.
- **Gateway fit.** Gateway = Host-header router to one upstream per TCP connection. A long-lived WebSocket is a single connection, so the "one upstream per connection" limit is fine. The Host name will be `paseo.sandbox.svc`, which needs `PASEO_HOSTNAMES`. The Gateway only serves loopback peers, so the desktop app must run on the same Mac. For a phone on another device, relay (or Tailscale on the host) is the path.
- **`publish` fit.** `publish = ["6767:6767"]` plus `PASEO_LISTEN=0.0.0.0:6767` gives `127.0.0.1:6767` on the host. Caveat: it collides with the desktop app's own bundled local daemon, which also defaults to `127.0.0.1:6767`. Use a different host port, e.g. `publish = ["6868:6767"]`, and add `127.0.0.1:6868` as a host in the app. Not verified whether the desktop app auto-starts its daemon on 6767 when it is occupied.
- **Allowlist.** Direct mode needs no additions. Relay mode needs `relay.paseo.sh`. The Allowlist is the enforcing mechanism: without `relay.paseo.sh` the daemon's relay connect gets a 403 on CONNECT and relay silently fails to establish, so docs/errors should say so.
- **Relay is the zero-config alternative** to listen/password/hostnames/publish, at the cost of trusting `relay.paseo.sh` for availability and metadata (IP, timing, sizes, session IDs; contents are E2E encrypted per `/docs/security`). It also works from any device. Both paths can be enabled at once.
- **Persistence interacts.** `persist = ["/home/sandbox"]` keeps `~/.paseo` (config.json, server id, daemon keypair), so a one-time `paseo daemon pair` survives restarts. Without `persist`, pairing breaks on every run.

## 5. Gaps in `examples/templates/paseo.toml` (observations, not edits)

Current file: `command = [... "exec paseo daemon run"]`, `persist`, Allowlist `openrouter.ai, models.dev, *.opencode.ai`, one OpenRouter Credential. It has no `publish`, no listen config, no password, and no `relay.paseo.sh`, so as written the daemon is unreachable from the host (loopback-only inside the guest, nothing published, relay off by default). It works only as a headless daemon driven from inside.

Suggested direction for a follow-up (not applied):
- Direct: `publish = ["6868:6767"]`, env `PASEO_LISTEN=0.0.0.0:6767`, `PASEO_PASSWORD=<ref>`, optional `PASEO_HOSTNAMES=.sandbox.svc` for the Gateway.
- Relay: `PASEO_RELAY_ENABLED=true`, add `relay.paseo.sh` to `[network].allow`; pair with `paseo daemon pair` run inside the Sandbox (`sandbox` has no documented exec path in what I read; check).
- Keep Paseo settings in the config, never in the template (CLAUDE.md rule: templates only install and start).

## 6. Open uncertainties

1. Does `HTTPS_PROXY` plus the Sandbox CA actually carry the relay WebSocket? Code says the proxy agent is used; not run in a real micro-VM. Verify with `scripts/e2e.sh`-style test. The relay is a plain tunnel, so the local CA should not matter, but Node would need `NODE_EXTRA_CA_CERTS` only if the Proxy MITM'd it.
2. The exact env var/key for `cors.allowedOrigins` and trusted proxies (docs name only `PASEO_TRUSTED_PROXIES`); only matters for a browser UI at a non-fixed origin.
3. Whether the Gateway preserves the original Host header and handles WebSocket upgrade correctly (not read in full); `PASEO_HOSTNAMES` handling for `paseo.sandbox.svc` not tested.
4. Password handling under the secrets-by-reference model (see section 3, item 2).
5. Behaviour of the desktop app when a remote host shares the default 6767 with its bundled daemon.
6. The docs/`bootstrap.ts` mismatch on relay default: docs and `resolveRelayConfig` say off for new homes; `bootstrap.ts` and `pairing-offer.ts` have `?? true` fallbacks when config is absent. Treat relay as off unless the config sets it, and set `PASEO_RELAY_ENABLED` explicitly.
7. Outbound hosts were found by grepping `packages/server/src` for URLs and `gh`/`npm` spawns, not by tracing at runtime; a real run with Proxy logs would give the definitive list.
