# Plan: desktop app (rune) as an alternative to the TUI

Status: agreed design, not implemented. Repos: `apple-container-sandbox` (new crate + core changes) and `apple-container-sandbox-templates` (tmux).

## Goal

A window for people who prefer a GUI to `sandbox tui`: list Sandboxes, start/stop them, read the events log, and work in terminals (agent + shells) inside the window.

## Decisions

| Area | Decision |
|---|---|
| Crate | New `crates/sandbox-desktop`, run with `cargo run -p sandbox-desktop`. No .app bundle, signing or notarization in v1. |
| UI toolkit | [rune](https://github.com/anomalyco/rune) (pre-release, Rust, wgpu). Pin one git `rev` of `dev`, copy its `[patch.crates-io]` block into the workspace `Cargo.toml`. All rune code lives in one module (`ui/`); logic stays rune-free so a toolkit swap is cheap. Upgrades are deliberate work. |
| Backend | Links `sandbox_core` directly. Not libsandbox, not shelling out to the CLI. |
| Scope (v1) | TUI parity (sandbox list: name/image/uptime; events-log tail; stop) plus start from a picked `sandbox.toml` or a template. No in-app config editor. |
| Layout | Left sidebar of Sandboxes, right pane with tabs for the selected Sandbox: agent, any number of shells, events log. Stop is a sidebar button. |
| Lifecycle | App is a viewer/controller. Sandboxes keep running when it quits; it re-reads state on launch. |
| Terminal | rune has no Ghostty embedding, so the app builds it: pty + VT engine + rune painting. |
| VT engine | Trait `VtEngine` with two impls: `libghostty-vt` (0.2.0, unstable, pin) and `alacritty_terminal`. Pick the default once both run. |
| Fidelity (v1) | True color, scrollback, keyboard + mouse input, selection/copy/paste, resize, Unicode in a monospace font. Deferred: ligatures, IME, hyperlinks, images, reading Ghostty config/themes. |
| Agent tab | Detached Sandboxes run the template command in a named tmux session; the tab runs `container exec -it sandbox-<name> tmux attach`. `container` has no `attach`, only `exec` and `logs`. |
| Shell tab | `container exec -it sandbox-<name> sh` in a pty. |
| Tests | Unit tests with a fake pty; rune headless snapshots for the UI; `scripts/desktop-e2e.sh` against a real micro-VM. |

## Work

### 1. Core (`crates/sandbox`, repo `apple-container-sandbox`)

1. `run()` takes an explicit `tty` option; stop sniffing stdin (`run.rs:151`). CLI sets it from `isatty` as today.
2. SIGHUP and SIGINT run the same teardown as SIGTERM (`run.rs:193-201`): stop container, kill proxy/forwarder, delete network, remove `state.json`.
3. `sandbox run -d`: re-exec self under `setsid` with `tty=false`, stdio to a per-sandbox log file in the data dir, return once `state.json` appears. Exposes the same via `sandbox_core::run`.
4. Pass `SANDBOX_DETACHED=1` into the guest when detached so the entrypoint can choose tmux. Placeholder-style env, no secret.
5. `exec_args(name, cmd: &[&str], tty) -> Vec<String>` building `container exec [-it] sandbox-<name> ...`, next to `container_args`. App and tests use it; no libsandbox change needed.
6. Verify (do not assume) what `container run --rm` does when `sandbox run` is killed; fix teardown if the container lingers.
7. Tests: arg-building unit tests; `-d` dry-run output; signal teardown test.

### 2. Templates (repo `apple-container-sandbox-templates`)

1. Install `tmux` in every template Dockerfile.
2. Entrypoint: when `SANDBOX_DETACHED=1`, run `CMD` in `tmux new-session -s agent` in the foreground (container ends when the session ends); otherwise `exec "$@"` as today.
3. Templates still hold no credentials, providers or hosts (existing unit test stays green). Rebuild and push images; confirm `scripts/templates-e2e.sh`.

### 3. Desktop crate (`crates/sandbox-desktop`)

Build in this order; each step is runnable on its own.

1. **Scaffold:** crate, rune dep + patch block, empty window. `cargo build` and `cargo clippy --all-targets` pass workspace-wide.
2. **State view:** poll `state::list()` every 1s; sidebar list; events-log tab via `state::log_tail`; stop button via `state::stop`. Parity with the TUI. Add a headless snapshot test.
3. **Start:** file picker for `sandbox.toml` / template chooser (uses `sandbox-config`), calls detached `run`; shows start errors from the log file.
4. **Pty + VT:** `pty` module (spawn argv, read/write/resize), `VtEngine` trait, `AlacrittyEngine` first (stable) then `GhosttyEngine`. Unit tests feed recorded byte streams and assert grid contents, plus a fake-pty round trip.
5. **Terminal widget:** paint the cell grid in rune (font metrics, cursor, colors, scrollback), key/mouse encoding, selection and clipboard, resize on window change.
6. **Tabs:** wire shell tab (`exec_args`), agent tab (`tmux attach`), tab lifecycle (closing a tab kills only the exec, never the Sandbox). Reattach after app restart.
7. **Polish:** empty/error states (container system not running, Sandbox gone while a tab is open).

### 4. Verification and docs

1. `scripts/desktop-e2e.sh`: start a Sandbox detached, attach shell and agent via the same code paths the app uses, type a command, assert output, quit the "app" and confirm the Sandbox is still up, then stop it. Needs Apple silicon, macOS 26, `container system start`.
2. Run the app by hand against a real Sandbox before calling it done (unit tests do not cover rendering or input feel).
3. `GLOSSARY.md`: add Desktop app; use Sandbox/Config/Template vocabulary in UI strings. Record the tmux-in-entrypoint choice as an ADR (it touches the templates rule "only tool install + start command").
4. Fix the stale nested-clone warning in the workspace `CLAUDE.md` (`apple-container-sandbox/sandboxing/` does not exist; the outer checkout is at `b87ea60`). Add the new crate and commands to its Commands/Architecture sections.

## Risks

- rune is pre-release with a fast-moving API and no PRs accepted; pin and port later if needed.
- `libghostty-vt` is 0.2.0 and unstable; the trait plus `alacritty_terminal` is the fallback.
- The terminal widget is the largest piece; step 3.5 is where the schedule will slip.
- tmux-in-entrypoint changes every template image and the "templates define only tool install and start command" rule.

## Out of scope

Ligatures, IME, hyperlinks, images, Ghostty config loading, in-app config editing, split panes, .app bundling/signing/release CI, libsandbox changes.
