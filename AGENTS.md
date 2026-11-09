Plasma is an all-Rust, TUI-first coding agent harness. It started as a fork of OpenCode v2; the TypeScript tree was deleted at the cutover (see `docs/upstream.md`). The desktop GUI lives in its own repository, `superaligned-to/plasma-gui`. Do not reintroduce web, desktop, remote-control, hosted or npm/Homebrew/Nix surfaces.

Principles: fast and light on the machine, a minimal system prompt and tool surface, native ACLP hooks, minimal Rust with few dependencies, providers as cells, and subagents and workflows that behave like Claude Code's.

## Crates

One Cargo workspace; see `docs/architecture.md` for the full map.

- `plasma-store` → `plasma-workflow`; `plasma-provider`, `plasma-tools`, `plasma-store`, `plasma-workflow` → `plasma-kernel` → `plasma-server` → `plasma-cli` (the `plasma` binary).
- The TUI is three crates with one direction: `plasma-protocol` → `plasma-tui-core` → `plasma-tui`. They depend on no server crate. The TUI talks to the server only through `plasma-protocol`; `crates/plasma-protocol/openapi.json` is the contract document and `crates/plasma-protocol/tests/contract.rs` fails when an operation it calls drifts. `plasma-tui-core` is a pure reducer (`AppState`, `Msg`, `Effect`) with no I/O.
- The server routes from `plasma_protocol::OPERATIONS`, so a path cannot drift from the client. When you change an operation, change the protocol crate, the server and `openapi.json` together and run `cargo test -p plasma-protocol --test contract`.
- Keep `docs/v1-surface.md` in step with the operations, events and TUI commands; `crates/plasma-tui-core/tests/surface.rs` checks it.
- The first-request prefix (system prompt plus tool schemas) has a token budget checked by `crates/plasma-kernel/tests/prompt.rs`. Keep tool descriptions short.
- Never add runtime calls to Anomaly/OpenCode-operated services (opencode.ai, models.opencode.ai, console, update endpoints). Provider integrations run only when the user configures them; the one default hosted call is `web_search` to Exa (`mcp.exa.ai`, queries only), disabled by `[web.search] provider = "none"` and never an Anomaly/OpenCode-operated service. Outside-service identifiers (models.dev IDs, OAuth client IDs, the Codex `originator`) keep their upstream spelling.

## Running

- `./install.sh` runs `cargo build --release --locked -p plasma-cli -p plasma-tui`, copies both binaries to `~/.local/share/plasma/bin` and links `plasma` into `~/.local/bin`.
- From source: `cargo build -p plasma-cli -p plasma-tui`, then `target/debug/plasma`. `plasma` finds `plasma-tui` next to itself, or uses `PLASMA_TUI_BIN`. No hot reload: rebuild and relaunch.
- `python3 -I script/smoke/plasma-rust-smoke.py` is the PTY smoke: a real pty, a mock OpenAI-compatible cell and isolated XDG directories. It covers launch, streaming, approval, allow-always, `!shell`, interrupt, quit, terminal restore and registration cleanup. Run it after user-visible changes.
- Config is `.plasma/` layers (`~/.plasma`, then each `.plasma/` down to the working directory: `config.toml`, `SYSTEM.md`, `APPEND.md`, `agents/`, `workflows/`), cells are `~/.config/plasma/cells/<name>/cell.toml`, data is under `~/.local/share/plasma`. The TUI reads `cli.json` for client settings and never writes it; its own state is `state.json` under the XDG state directory and its log is `~/.local/share/plasma/log/tui.log`. See `docs/settings.md`.

## TUI Theme Tokens

- The Rust TUI has one palette, Console, in `crates/plasma-tui/src/theme.rs`. Style text through a semantic `TextRole` (`Theme::style`, `Theme::fg`), never with a literal `Color`, RGB value or ANSI index in a component.
- Colour carries state only: `Running`, `Waiting`, `Done`, `Failed`, `Queued`. Use `Primary`, `Dim`, `Faint`, `User` and `Code` for text weight, `Rule`, `BarFill` and `BarTrack` for structure, and `Phase(n)` only for workflow phases. Role identity (planner, reviewer, …) is a `Role` mark, never a colour. Do not borrow a state role because its colour looks right.
- If no role fits, add one to `TextRole` with its Console RGB value and its role-based 16-colour fallback (`TextRole::ansi16`), then use it. Do not repurpose the nearest-looking role.
- Glyphs come from `Theme` helpers (`check`, `cross`, `bullet`, `arrow`, `rule`, `hbar`, …), so the ASCII tier has a fallback for every glyph. A tier must never change layout: emoji marks keep their two cells.
- When changing the palette, roles or glyphs, verify every colour tier (`truecolor`, `256`, `16`, `mono`, including `NO_COLOR`, which keeps bold and italic) and both glyph tiers (`PLASMA_GLYPHS=blocks|ascii`), and run `cargo test -p plasma-tui`, which includes `tests/theme.rs` and `tests/tiers.rs`. See `docs/themes.md`.

## Branch Names

Use a short branch name of at most three words, separated by hyphens. Do not use slashes or type prefixes such as `feat/` or `fix/`.

Examples: `session-recovery`, `fix-scroll-state`, `provider-cells`.

## Commits and PR Titles

Use conventional commit-style messages and PR titles: `type(scope): summary`. The commit hook accepts exactly one title line.

Valid types are `feat`, `fix`, `docs`, `chore`, `refactor`, and `test`. Scopes are optional; use the affected crate or area, e.g. `kernel`, `server`, `tui`, `cli`, `provider`, `tools`, `store`, `workflow`.

## Style

- Keep things in one function unless composable or reusable. Do not extract single-use helpers preemptively.
- Validate unknown values once at the boundary that owns them (HTTP input, config files, provider streams, cell files) and pass typed values inward.
- Before adding complexity for a speculative race or security edge case, explain the failure mode, likelihood and cost and get buy-in.
- Workspace lints forbid `unsafe` and deny `unwrap`, `expect` and `panic` outside tests. Return typed errors and translate them once at the edge (the server maps kernel errors to status codes).
- Keep dependencies few; justify a new one by what it replaces. Prefer what is already in `Cargo.lock`.
- Keep durable events minimal: record irreducible facts and derive the rest by folding the ordered history into projections.
- One step is one logical model call. "Turn" is everything from prompt promotion until the session goes idle.
- Comments only for non-obvious constraints and surprising behaviour.

## Testing

- Test the real implementation, not copies of its logic: the real reducer and renderer (`crates/plasma-tui-core/tests`, `crates/plasma-tui/tests` with a ratatui `TestBackend`), the real store on a temp dir, the real server over a socket with a fake provider cell.
- Avoid mocks; a local TCP server replaying recorded provider streams is the provider fake.

## Checks

- `./script/gate` from the repository root is the gate: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo build --workspace --locked` and `cargo test --workspace --locked`. CI (`.github/workflows/rust.yml`) runs it plus the release replay budget, the PTY smoke and an install check.
- During focused iteration, run `cargo test -p <crate>` and `cargo clippy -p <crate> --all-targets -- -D warnings`.
