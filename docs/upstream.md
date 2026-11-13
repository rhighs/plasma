# Upstream

Plasma began as a downstream of [OpenCode v2](https://github.com/anomalyco/opencode) (branch `v2`, base commit `c0d49f101c3079f4fb3f08af4026fb5cb0873745`, 2026-09-27). The TypeScript server, runtime and CLI were replaced by the Rust workspace in `crates/` and deleted at the cutover. Git history keeps the TypeScript implementation.

Upstream changes are no longer merged. The `upstream` remote, if you keep it, is a behaviour reference only: port a feature by hand to the Rust crates, against `crates/plasma-protocol/openapi.json` for anything the TUI calls.

Divergences that remain:

- The project, binary, paths and environment variables are named `plasma`. Data lives under `~/.local/share/plasma` and config under `~/.config/plasma`; an installed `opencode` never shares them. OpenCode's `opencode.json` is not read.
- Names an outside service defines keep their upstream spelling: models.dev provider IDs, OAuth client IDs and the Codex `originator`.
- The native Claude Code backend is deferred. `claude-code` is unavailable until its tool bridge enforces Plasma permissions and its sessions and events are integrated.
- No runtime call reaches Anomaly/OpenCode-operated services (opencode.ai, models.opencode.ai, console, update checks). The one exception is the `opencode-go` provider cell, which calls `opencode.ai/inference/go` only after you give it a key with `/login opencode-go <key>` or `OPENCODE_API_KEY`.
