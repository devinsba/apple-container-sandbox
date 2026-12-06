# Claude Code remote access: what a Sandbox must allow

Ticket: devinsba/apple-container-sandbox#2 (child of #1). Planning only; no code changed.
Researched 2026-12-06 against Anthropic's Claude Code docs (code.claude.com). "Remote access" is read as **Remote Control** (claude.ai/code and the Claude mobile apps driving a Claude Code session running locally). Cloud sessions (claude-code-on-the-web) run on Anthropic infrastructure and are out of scope.

Vocabulary follows GLOSSARY.md (Sandbox, Guest, Host, Proxy, Allowlist, Credential, Placeholder, Gateway, Template).

## Short answer

1. **Network is the easy part.** Remote Control is outbound HTTPS only, port 443, to the Anthropic API. No inbound port and no relay we must host, so no `publish` and no Gateway work.
2. **Auth is the blocker.** Remote Control needs a full-scope claude.ai login (what `/login` produces). A `CLAUDE_CODE_OAUTH_TOKEN` (from `claude setup-token`) and an `ANTHROPIC_API_KEY` both cannot establish a Remote Control session. The claude Template's current Credential shape (both of those) therefore cannot support Remote Control as-is.
3. The full-scope login is a stored, refreshing OAuth credential in `~/.claude/.credentials.json`. Putting it in the Guest's persisted `HOME` puts real tokens in the Guest, which conflicts with "Guest only sees Placeholders" (ADR 0002). Making it work without that needs new Proxy behaviour (see Options).

## What Remote Control needs

### Network

| Claim | Source |
|---|---|
| "Your local Claude Code session makes outbound HTTPS requests only and never opens inbound ports on your machine. ... it registers with the Anthropic API and polls for work. ... the server routes messages between the web or mobile client and your local session over a streaming connection." | Remote Control, "Connection and security" |
| "All traffic travels through the Anthropic API over TLS ... multiple short-lived credentials, each scoped to a single purpose." | same |
| "Remote Control requires access to the Anthropic API on port 443." | Remote Control, Troubleshooting ("Remote credentials fetch failed") |
| Not available if `ANTHROPIC_BASE_URL` points at a host other than `api.anthropic.com`, on Bedrock/Vertex/Foundry, or via a Claude apps gateway. | Remote Control, Requirements |
| Unavailable if `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` or `CLAUDE_CODE_DISABLE_FEATURE_FLAGS` is set (needs feature-flag evaluation, fetched from `api.anthropic.com`). `DISABLE_TELEMETRY`/`DO_NOT_TRACK` are fine on v2.1.283+. | Remote Control, Requirements; Network config, host table |
| Session transcript is stored on Anthropic servers while connected; ZDR and HIPAA orgs cannot enable it. | Remote Control, "Connection and security" |

Host list (Allowlist), from Anthropic's "Network access requirements" table filtered to what Remote Control touches:

- `api.anthropic.com`: API requests, feature-flag fetches, telemetry; and, per the quotes above, Remote Control registration, polling, credential fetch and streaming. **Required.** Already in the claude Template's Allowlist.
- `platform.claude.com`: "OAuth token exchange, refresh, and revocation also go to this host for claude.ai accounts." **Required** for a refreshing login (not for a static `CLAUDE_CODE_OAUTH_TOKEN`).
- `claude.ai`, `claude.com`, `sso.claude.com`, `hcaptcha.com`: interactive browser sign-in only. Not needed in the Guest if login happens on the Host.
- `mcp-proxy.anthropic.com`: claude.ai MCP connectors; only for claude.ai-authenticated sessions, optional (`ENABLE_CLAUDEAI_MCP_SERVERS=false` turns it off).
- Optional/unrelated: Datadog intake hosts (telemetry), `downloads.claude.ai`, `registry.npmjs.org`, `github.com` (plugins), `storage.googleapis.com`.

Not documented: which exact hostname carries the "streaming connection". Anthropic's docs say only "the Anthropic API". See open uncertainties.

### Auth

| Claim | Source |
|---|---|
| Needs a Pro/Max/Ultra/Team/Enterprise plan; "API keys are not supported." | Remote Control, Requirements |
| `claude setup-token` / `CLAUDE_CODE_OAUTH_TOKEN` "can't establish Remote Control sessions or fetch claude.ai connectors." Error: `Remote Control requires a full-scope login token`; fix is `claude auth login`. | Authentication, "Generate a long-lived token"; Remote Control, Troubleshooting |
| With `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` or `apiKeyHelper` in use: `Remote Control requires claude.ai subscription auth.` Remove them. | Remote Control, Troubleshooting |
| Precedence: `ANTHROPIC_AUTH_TOKEN` > `ANTHROPIC_API_KEY` > `apiKeyHelper` > `CLAUDE_CODE_OAUTH_TOKEN` > profiles > `/login` subscription OAuth. An earlier one set in the Guest env shadows the login. | Authentication, "Authentication precedence" |
| `setup-token` tokens last one year; the command does not save the token anywhere. | Authentication |
| Full-scope login storage: macOS Keychain, else `~/.claude/.credentials.json` (mode 0600); Linux always the file, under `CLAUDE_CONFIG_DIR` if set. | Authentication, "Credential management" |
| Stored logins expire: "A Remote Control session that outlives the login disconnects until you sign in again." `claude auth status --text` shows the end date. | Authentication, "Renew an expiring login" |
| Optional Trusted Devices policy is enforced on the viewing device (browser/phone), not the Guest. | Remote Control, Trusted Devices |

### Process behaviour relevant to a Template

- Start command is `claude remote-control` (alias `rc`; server mode, many sessions, `--spawn`, `--capacity`) or `claude --remote-control` / `/remote-control` in an interactive session.
- First run asks `Enable Remote Control? (y/n)` and, in an untrusted directory, `Trust <directory>? [y/N]`; without a terminal it exits with `Workspace not trusted`. Both answers persist, so they must survive in the persisted `HOME` (`~/.claude.json`) or be pre-seeded.
- Server mode gives up and exits after roughly 10 minutes of network outage; interactive sessions retry. A restart policy is needed for unattended use.
- `--sandbox` / `--no-sandbox` were removed in v2.1.300 and now error. Irrelevant here (the micro-VM is the sandbox).
- The process is the endpoint: "your computer has to stay on and the claude process has to keep running."

## Conflicts with `--internal` network and the Proxy as only egress

| Requirement | Conflict? |
|---|---|
| Outbound HTTPS 443 to `api.anthropic.com` | No. Allowlisted, and the Proxy already injects a Credential for this host (so it is already MITM-decrypted). |
| No inbound connections; remote clients reach the Guest through Anthropic's relay | No. Nothing to `publish`; the Gateway (`*.sandbox.svc` DNS, Host-header router) is not involved. |
| Long-lived streaming connection plus polling | Unverified. The Proxy MITMs credentialed hosts; neither README nor the docs say whether a long-lived streaming/SSE/WebSocket exchange passes without buffering or timeouts. Needs a real-VM test. Claude Code's own idle watchdogs are 180-300 s on API streams (Network config, "Streaming idle watchdogs"). |
| Auth needs a full-scope login, not a header-injectable static secret | **Yes.** The Credential model (host + header + prefix + `source = env:/keychain:`, plus a Placeholder env var) injects one static value per request header. That fits `CLAUDE_CODE_OAUTH_TOKEN` and `ANTHROPIC_API_KEY`, which Anthropic says cannot start Remote Control. A full-scope login is an access token plus a refresh token, rotated via `platform.claude.com`, held by the CLI in a credentials file. No static Secret source exists for it. |
| Where the full login lives | **Yes.** If `claude auth login` runs in the Guest, real access and refresh tokens land in the persisted `/home/sandbox/.claude/.credentials.json`: real secrets in the Guest, contrary to ADR 0002 and the Glossary definition of Guest. |
| Guest env must not set `ANTHROPIC_API_KEY` / `CLAUDE_CODE_OAUTH_TOKEN` / `ANTHROPIC_AUTH_TOKEN` | **Yes, for the existing claude config.** `examples/templates/claude.toml` sets Placeholder env vars `CLAUDE_CODE_OAUTH_TOKEN` and `ANTHROPIC_API_KEY`. By the precedence list these outrank the login and trigger the "requires claude.ai subscription auth" / "full-scope login token" errors. A Remote Control Config must drop `placeholder_env` for both. |

## Options for the claude Template (decision for the parent issue; not made here)

- **A. Declare Remote Control unsupported.** Keep the current Credential shape. Document that `claude remote-control` refuses with "requires a full-scope login token". Zero code.
- **B. Proxy-brokered login (preserves the isolation model).** Host holds the full login; Guest holds a credentials file with Placeholder tokens; Proxy swaps the `Authorization` bearer on `api.anthropic.com` and handles the `platform.claude.com` refresh (answering with Placeholder tokens, keeping real ones on the Host). Needs a new Secret source kind (OAuth login with refresh) and refresh-response rewriting in `sandbox-proxy`, plus an Allowlist entry for `platform.claude.com`. Unknown whether Claude Code accepts opaque placeholder tokens in `.credentials.json`.
- **C. Log in inside the Guest.** Works with `allow = ["api.anthropic.com", "platform.claude.com"]` (the login URL can be opened in the Host's browser). Cost: real, refreshable tokens persisted in the Guest `HOME`. Contradicts ADR 0002; would need an explicit opt-in exception.

## Proposed shape if B or C is pursued

- Allowlist: `api.anthropic.com`, `platform.claude.com` (add `mcp-proxy.anthropic.com` only if claude.ai connectors are wanted).
- Credential: not the current env-var Bearer. B needs a login-backed Secret source; C has none (the Guest holds the token).
- Do not set in the Guest: `ANTHROPIC_BASE_URL`, `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN`, `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`, `CLAUDE_CODE_DISABLE_FEATURE_FLAGS`.
- Start command: `claude remote-control` (optionally `--spawn session`) under a restart policy; pre-accept the enable and trust prompts in the persisted `HOME`.
- `publish` and Gateway: none.
- Keep `persist = ["/home/sandbox"]` (holds `~/.claude.json` trust/enable state; under C also the credentials file).

## Open uncertainties (need a real-VM test)

1. Exact hostnames for Remote Control registration, polling and streaming. Docs say only "the Anthropic API"; the one host-specific statement is that `ANTHROPIC_BASE_URL` must be `api.anthropic.com`. Capture by running `claude remote-control --debug` through the Proxy and reading 403s.
2. Whether the Proxy's MITM path survives the long-lived streaming connection (buffering, idle timeouts, HTTP/2 or WebSocket upgrade).
3. Whether Option B's placeholder tokens are acceptable to Claude Code (client-side validation, expiry, scopes) and how refresh-token rotation interacts with a Host copy of the same login.
4. Whether `claude remote-control` can have its first-run prompts pre-seeded non-interactively (docs: exits with `Workspace not trusted` when stdin/stdout are not a terminal).
5. Docs drift fast (version gates such as v2.1.283 and v2.1.300 appear); re-check before implementing. README records only that `claude -p` inference works with the Placeholder and injected key, which is consistent with, not evidence for, Remote Control.

## Sources

- https://code.claude.com/docs/en/remote-control.md (Requirements; Start a session; Connection and security; Trusted Devices; Limitations; Troubleshooting)
- https://code.claude.com/docs/en/authentication.md (Authentication precedence; Credential management; Generate a long-lived token; Renew an expiring login)
- https://code.claude.com/docs/en/network-config.md (Network access requirements; Streaming idle watchdogs)
- Repo: README.md, GLOSSARY.md, docs/adr/0002-secrets-stay-on-host.md, examples/templates/claude.toml
