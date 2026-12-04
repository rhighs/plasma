# Plasma

Plasma is an all-Rust, TUI-first coding agent. Keep it fast, lightweight and minimal; avoid unnecessary dependencies, tools and system-prompt growth. Do not add web, desktop, remote-control, hosted or npm/Homebrew/Nix surfaces. `integrations/` is the one exception: opt-in editor plugins that ship no binary and are built and tested outside the Rust workspace. See `docs/architecture.md` and `docs/upstream.md`.

## Architecture

- Ship one `plasma` binary. It runs the TUI or `plasma run` / `plasma ask` in the foreground with the kernel in the same process. Exiting ends session work; saved sessions can reopen later.
- Keep the TUI reducer pure. Use in-process calls and events for its runtime integration. Do not add a listener or detach the session runtime. Session-owned `monitor` tool jobs are the only scheduled work: macOS runs each check without starting a session.
- Keep tool descriptions short; `crates/plasma-kernel/tests/prompt.rs` checks the prompt budget.
- Do not call Anomaly/OpenCode-operated services at runtime. Provider integrations require user configuration, except the one default hosted call: `web_search` to Exa (`mcp.exa.ai`), disabled with `[web.search] provider = "none"`. Retain upstream spelling for external identifiers.
- Persist irreducible facts and derive projections from events. A step is one logical model call; a turn lasts from prompt promotion until the session is idle.
- Memory is external MCP only: Plasma has no built-in memory system. Connect memory services (such as BFM or any other memory server) as ordinary MCP servers under `[mcp.<name>]`; do not add recall injection, capture, `/memory` commands, or memory-vendor-specific code to Plasma.

## Development

- For development and verification, do not build with `--release` or run `./install.sh`. When checks need the binary, build with `cargo build -p plasma-cli --bin plasma` in the worktree's target directory.
- Do not connect to or signal the user's running Plasma or use their credentials or session data. Run tests with temporary HOME and XDG directories.
- To reproduce or verify TUI behavior end to end, drive the real TUI in an isolated session with `script/tui-drive/drive.py` (see its README).
- See `docs/settings.md` for configuration and state locations.
- Use semantic `TextRole` styles and `Theme` glyph helpers, not literal colors or glyphs in TUI components. State colors represent state, not agent identity. Add a role when needed rather than repurposing one.
- For theme changes, verify all color tiers (including `NO_COLOR`) and both glyph tiers; run `cargo test -p plasma-tui`. See `docs/themes.md`.
- Prefer simple, local code. Validate external input at its boundary, return typed errors, and do not write code comments (express intent through names, types, tests, or commit messages). Workspace lints forbid `unsafe` and deny `unwrap`, `expect` and `panic` outside tests.
- Before adding complexity for a speculative race or security edge case, explain the failure mode, likelihood and cost and get buy-in.

## Checks

- Test real implementations rather than copies; use a local provider replay server instead of mocks where possible.
- Run `script/affected` and `script/check-comments` before pushing: `script/affected` tests (or, with `clippy`, lints) only the crates a change reaches plus their dependents, and `script/check-comments` enforces the zero-comments rule across code and config files.

## Git

- Branch names: at most three hyphen-separated words, without slashes or type prefixes.
- Commit and PR titles: `type(scope): summary`, with optional scope and type `feat`, `fix`, `docs`, `chore`, `refactor` or `test`. Commit titles must be one line.
