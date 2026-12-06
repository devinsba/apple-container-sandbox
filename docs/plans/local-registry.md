# Plan: local image registry as a system service

Status: agreed design, not implemented. Repo: `apple-container-sandbox` (outer checkout; the "nested clone" in CLAUDE.md does not exist on disk).

## Goal

Store images layered on top of templates in a registry that runs as a Sandbox, and pull from it to start other Sandboxes.

```
# Dockerfile: FROM ghcr.io/devinsba/apple-container-sandbox-templates/pi:latest ...
container build -t registry.sandbox.sys/my-pi:1 .
container image push registry.sandbox.sys/my-pi:1
# sandbox.toml
image = "registry.sandbox.sys/my-pi:1"
```

## Decisions

| Area | Decision |
|---|---|
| Image creation | Dockerfile `FROM <template>` + `container build`. No snapshot/commit support. |
| Who pulls | Host only (`container run` on the host). Guests never reach the registry, so ADRs 0001-0003 stand. |
| Registry sandbox | Built into the `sandbox` binary: fixed name `registry`, image `docker.io/library/registry:3`, empty allowlist (no egress), storage persisted in the data dir. No user-editable config, no new template. |
| Lifecycle | Mirrors the gateway: `sandbox registry serve\|install\|uninstall\|status`, launchd via install, on-demand start from `sandbox run`. |
| Name | `registry.sandbox.sys`, no port in the ref. `.sys` = system services; `.svc` stays for sandboxes. |
| DNS | Existing gateway DNS (127.0.0.1:5354) answers both `*.sandbox.svc` and `*.sandbox.sys`. `gateway install` also writes `/etc/resolver/sandbox.sys` (same admin prompt). Existing installs must re-run `install`. |
| Transport | https only. No `--scheme http` anywhere. Gateway adds a `:443` listener that picks the cert by SNI and forwards plain HTTP to the registry sandbox's published port. Only the gateway holds the leaf key. |
| CA | Dedicated CA, separate from the proxy MITM CA, name-constrained to `sandbox.sys`. CA 10 years; leaf minted at gateway start, 1 year. |
| Trust | `sandbox registry trust\|untrust` add/remove the CA in the login keychain (prompts once; never implicit). |
| `sandbox run` | Auto-starts the registry for refs under `registry.sandbox.sys`. Fails fast, naming the fix, if the gateway/`.sys` resolver is missing (`sandbox gateway install`) or the CA is untrusted (`sandbox registry trust`). |
| Build | `container build FROM registry.sandbox.sys/...` is expected to work directly (builder fetches via the host helper). Re-verify against a cold content store; fall back to documenting a pre-pull if it doesn't. |

Out of scope: auth, multi-machine, `sandbox image` wrappers, garbage collection, templates-repo changes, guests pulling.

## Verified facts (container 1.7.1)

- Host `container image push/pull/run` over https works once the CA is in the login keychain; no helper restart needed. Untrusted gives `-9808 bad certificate format`.
- `container build FROM <tls registry image>` succeeded with the image removed from the local store and the CA trusted (cached blobs not ruled out).
- `--scheme http` is required for plain http even on `localhost` (moot: http is dropped).
- No supported way to add a CA via env/flags (`SSL_CERT_FILE` is filtered from the helper, apple/container#305 open), so keychain is the only route.
- `-p` works on the default network; irrelevant to us since the sandbox uses the forwarder.

## Steps

1. **sandbox-proxy / CA** (`crates/sandbox-proxy/src/ca.rs` or a new module): second CA under `<data>/registry-ca/` with `name_constraints` permitting `sandbox.sys`; function to mint a leaf for `registry.sandbox.sys`. Never regenerate existing files. Unit tests: constraint present, leaf SAN, leaf chains to CA.
2. **Gateway** (`crates/sandbox/src/gateway.rs`): DNS answers `sandbox.sys` zone like `.svc`; `:443` TLS listener (bind `[::]:443`, IPv4 best effort, loopback peers only) with SNI routing to a system-service table (`registry` -> sandbox `registry`, guest port 5000); `install()` writes `/etc/resolver/sandbox.sys` (skip if present). Reuse the streaming `copy_bidirectional` path.
3. **Registry sandbox** (`crates/sandbox`, new `registry.rs`): built-in `Config` (name `registry`, image `registry:3`, `publish`, `persist` for `/var/lib/registry`, no allowlist). `serve|install|uninstall|status` mirroring gateway; `trust|untrust` via `security add-trusted-cert -r trustRoot -p ssl -k login.keychain-db` / `remove-trusted-cert` + `delete-certificate`.
4. **`run.rs`**: detect image refs under `registry.sandbox.sys`; `ensure_running` for gateway + registry; preflight checks (resolver file exists, `security verify-cert`) with actionable errors. Unit tests for ref detection and preflight messages. Keep `--dry-run` output accurate.
5. **Docs**: README build-push-run section; `docs/adr/0005-local-registry-is-a-system-sandbox.md`, `0006-sys-zone-and-tls-for-system-services.md`; GLOSSARY entries for Registry and System service (use "Registry", "Gateway" per GLOSSARY, avoid listed alternatives).
6. **Verification** (real environment, per `verify-in-real-environment`): `scripts/registry-e2e.sh` - install gateway, trust CA, start registry, build `FROM` a template, push, `sandbox run` from the ref; plus the cold-store `FROM registry...` build; confirm macOS enforces the `sandbox.sys` name constraint (try a leaf for another name).

## Risks / open checks

- macOS enforcement of the name constraint is untested (needs `.sys` DNS).
- Cached blobs may have masked a builder pull failure in the one build test.
- `:443` unprivileged bind relies on the same wildcard-address behaviour as `:80`; IPv4 can lose to another listener.
- Gateway routes once per TCP connection; SNI routing must happen at accept time.
- `gateway install` skips existing resolver files, so a `.sys` file needs its own existence check.
