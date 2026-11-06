![plasma](docs/assets/banner.jpg)

# plasma

plasma is a terminal coding agent. You run `plasma` in a project; a Rust terminal UI connects to a local background server, and the server runs the agent: it reads and edits files, runs shell commands, and starts subagents and workflows. It does not stop to ask for permission, but `deny` rules you write still block. Sessions, workflow runs and tasks are stored in a local SQLite database, so they survive Esc, restarts and crashes.

Status: the server and runtime are TypeScript on Bun (`packages/`); the TUI is Rust (`crates/`). The server is being rewritten in Rust ([`docs/plans/2026-10-26-001-refactor-rust-plasma-core-plan.md`](docs/plans/2026-10-26-001-refactor-rust-plasma-core-plan.md)). Cells, modules that extend the harness, are designed and not built yet.

macOS and Linux (glibc or musl), x64 and arm64; Windows x64 through `install.ps1`.

## Install

Prerequisites:

- [Bun](https://bun.sh) exactly 1.4.2, the version pinned in `package.json`; the installer stops on any other version.
- Rust and `cargo` from [rustup](https://rustup.rs). `rust-toolchain.toml` pins the toolchain and rustup installs it on the first build.
- `git`, and an API key for a model provider or a local OpenAI-compatible server.

```sh
git clone https://github.com/superaligned-to/plasma
cd plasma
./install.sh
```

`install.sh` runs `bun install --frozen-lockfile`, builds `packages/cli/dist/plasma` (CLI and server) and `packages/cli/dist/plasma-tui` (the Rust client), and links both into `~/.local/bin` (or `$PLASMA_BIN_DIR`). On Windows run `powershell -ExecutionPolicy Bypass -File install.ps1`. `bun run unlink` removes the links.

`plasma` launches `plasma-tui` from next to its own executable; set `PLASMA_TUI_BIN` to use another build. A client whose version does not match is refused.

## Run

```sh
cd ~/code/my-project
plasma
```

The first launch starts a background server, then opens the TUI as a small viewport at the bottom of the terminal; everything above it stays ordinary scrollback.

- Connect a provider with `plasma auth login`, or export its key (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, …) before starting. Local endpoints go under `providers` in `plasma.json`.
- `ctrl+m` opens the model list, `ctrl+c` interrupts the running turn, `ctrl+o` expands the newest tool run, `ctrl+w` opens workflows.
- Ask for the built-in Ultra workflow in a prompt, or include `ultracode` to have the agent write and run a workflow for the task.

## How it works

```text
TUI (crates/plasma-tui*) ──HTTP + SSE──▶ server (packages/server) ──▶ core (packages/core) ──▶ packages/ai
                                                                        │
                                              SQLite ~/.local/share/plasma/plasma-<channel>.db
```

- `plasma` finds or starts one background server per channel (`stable` for the installed binary, `local` for source runs) on `127.0.0.1`, registered in `~/.local/state/plasma/service-<channel>.json` (mode 0600). It hands the server URL and password to `plasma-tui` on stdin.
- Sessions live in the server, so closing the TUI does not stop a running agent and several TUIs can attach. `--standalone` runs a private server that exits with the TUI; `plasma serve` runs only the server.
- A prompt is admitted to a durable inbox, the runner assembles instructions, history and tools, makes one model call per step, runs tool calls inside the step, and loops until the model stops calling tools. Compaction writes a checkpoint near the context limit.

[`docs/architecture.md`](docs/architecture.md) has the ownership table for each subsystem.

## Documentation

| Document | Contents |
|---|---|
| [`docs/configuration.md`](docs/configuration.md) | `plasma.json`, providers, agents, MCP entries, TUI settings, environment variables |
| [`docs/features.md`](docs/features.md) | Permissions, sessions, goals, workflows, subagents, tools, providers, skills, MCP, hooks, themes |
| [`docs/cli.md`](docs/cli.md) | Command-line reference |
| [`docs/troubleshooting.md`](docs/troubleshooting.md) | FAQ and troubleshooting |
| [`docs/cheatsheet.md`](docs/cheatsheet.md) | Every TUI key and slash command |
| [`docs/workflows.md`](docs/workflows.md) | Workflows, tasks, mailbox, hooks |
| [`docs/tui-interfaces.md`](docs/tui-interfaces.md) | The Rust TUI's screen contract |
| [`docs/settings.md`](docs/settings.md), [`docs/skills.md`](docs/skills.md), [`docs/themes.md`](docs/themes.md) | Client files, skill locations, palette and terminal tiers |
| [`docs/harnesses.md`](docs/harnesses.md) | Server-owned Codex and Claude Code harnesses |
| [`docs/upstream.md`](docs/upstream.md) | Relationship to OpenCode v2 and intentional divergences |
| [`AGENTS.md`](AGENTS.md) | Rules for agents changing this repository |

## Development

plasma is a lean fork of [OpenCode v2](https://github.com/anomalyco/opencode). The desktop GUI lives in [superaligned-to/plasma-gui](https://github.com/superaligned-to/plasma-gui).

```sh
bun install --frozen-lockfile
bun run fix:dependencies
cargo build -p plasma-tui
PLASMA_TUI_BIN=$PWD/target/debug/plasma-tui bun run dev   # CLI from source, channel local
bun run build                                              # dist/plasma and dist/plasma-tui
bun run check                                              # TypeScript gate
./script/gate                                              # Rust gate: fmt, clippy, build, tests
cd packages/core && bun run test                           # Bun tests run per package
```

`script/smoke/tui-rust-smoke.sh` is the PTY smoke test (launch, streaming, approval, interrupt, quit, terminal restore). `script/screenshots/take.sh` regenerates `docs/screenshots/`. Frame-time budgets are in [`docs/benchmarks.md`](docs/benchmarks.md).

| Path | What it is |
|---|---|
| `packages/cli` | The `plasma` binary: commands, service discovery, `cli.json`, keybind manifest, TUI launch, build |
| `crates/plasma-tui` | The Rust terminal UI: terminal, keys, rendering, overlays, logs |
| `crates/plasma-tui-core` | The TUI's pure `AppState` reducer |
| `crates/plasma-protocol` | The TUI's HTTP and SSE client, checked against `packages/protocol/openapi.json` |
| `packages/server`, `packages/protocol`, `packages/client` | HTTP API server, its contract, and the generated TypeScript client |
| `packages/core`, `packages/ai` | Runtime (sessions, runner, agents, tools, workflows, MCP, providers, storage) and model transports |
| `packages/schema`, `packages/plugin`, `packages/util` | Shared schemas, the server plugin API, utilities |
| `packages/aclp`, `packages/codemode`, `packages/merman`, `packages/rooms` | ACLP hooks, confined code execution, diagram rendering, the rooms plugin |
| `packages/http-recorder`, `packages/simulation`, `packages/httpapi-codegen`, `packages/script` | Test support, client code generation, build helpers |
| `plugins/` | User-facing plugins |
| `script/` | Gate, smoke tests, PTY harness, screenshots, rename tooling, lint rules |

## Security

- plasma runs commands and edits files without asking. Run it where that is acceptable, and write `deny` rules for what must never happen.
- The background server binds `127.0.0.1` and requires HTTP basic auth. If you bind `serve` elsewhere with `--hostname`, set `PLASMA_PASSWORD` and treat the port as a remote shell.
- API keys from `plasma auth login` are stored in the local SQLite database under `~/.local/share/plasma`, not in config files.
- The server password reaches the TUI on stdin, never argv. `state.json` and `tui.log` are mode 0600 and log lines are redacted. The agent's scratch directory is `<tmpdir>/plasma-<uid>`, mode 0700.
- No telemetry and no update checks. Only the providers and MCP servers you configure are contacted.
