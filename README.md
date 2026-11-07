![plasma](docs/assets/banner.jpg)

# plasma

plasma is a terminal coding agent written in Rust. Run `plasma` in a project: one process runs the agent kernel and a local server, and the Rust terminal UI attaches to it. The agent reads and edits files, runs shell commands, asks before anything a rule does not allow, and starts subagents and workflows. Sessions, tasks and workflow runs live in a local SQLite event log, so they survive interrupts, restarts and crashes.

macOS and Linux, x64 and arm64.

## Install

Prerequisites: Rust and `cargo` from [rustup](https://rustup.rs) (`rust-toolchain.toml` pins the toolchain), `git`, and a model provider: an API key, a ChatGPT subscription, or a local OpenAI-compatible server.

```sh
git clone https://github.com/superaligned-to/plasma
cd plasma
./install.sh
```

`install.sh` builds `plasma` and `plasma-tui` in release mode, copies them to `~/.local/share/plasma/bin` (or `$PLASMA_INSTALL_DIR`) and links `plasma` into `~/.local/bin` (or `$PLASMA_BIN_DIR`).

## Run

```sh
cd ~/code/my-project
export ANTHROPIC_API_KEY=...        # or OPENAI_API_KEY, OPENROUTER_API_KEY, ...
plasma
```

- Pick a default model in `~/.plasma/config.toml` (`model = "anthropic/claude-sonnet-4-5"`) or with `PLASMA_MODEL`; `ctrl+m` switches the session's model.
- `plasma login chatgpt` uses a ChatGPT subscription instead of a key.
- Any OpenAI-compatible endpoint is a cell: drop a `cell.toml` in `~/.config/plasma/cells/<name>/`. See [settings](docs/settings.md#cells).
- `plasma doctor` prints paths, cells, credentials, the default model and the size of the first request.
- Settings nest: `~/.plasma/` applies everywhere and every `.plasma/` between `~` and the working directory stacks on top. `plasma init` creates `.plasma/config.toml` (model, rules) here. Add `SYSTEM.md` to replace the system prompt or `APPEND.md` to extend it; `plasma config` shows the layers in effect and `plasma config --prompt` prints the prompt. See [settings](docs/settings.md#project-settings-plasma).
- `plasma sessions`, `plasma trace last` and `plasma insights` show past sessions, their tool calls and usage, and where tokens were wasted; the `harness-optimizer` subagent turns that into ranked prompt edits. See [insights](docs/insights.md).
- `ctrl+c` interrupts the running turn, `ctrl+w` opens workflows, `!cmd` runs a shell command.

## How it works

```text
plasma-tui ──HTTP + SSE──▶ plasma-server ──▶ plasma-kernel ──▶ provider cells
                                                 │ tools · hooks (ACLP) · agents · workflows
                                                 ▼
                                   SQLite event log ~/.local/share/plasma/kernel.db
```

- One prompt runs at a time per session; others queue. Each step is one model call; tool calls run inside it, and the loop continues until the model stops calling tools.
- The system prompt and tool schemas are kept small: the first request for an empty project is under 1k tokens, checked by a test.
- Kernel lifecycle points are [ACLP](https://github.com/superaligned-to/aclp) standard events, so an ACLP server can observe, rewrite or deny model and tool calls.
- The `agent` tool starts subagents in child sessions, in the foreground or background. Workflow scripts use the same `agent`, `parallel`, `pipeline` and `phase` API as Claude Code and run on embedded QuickJS with a durable journal.

[`docs/architecture.md`](docs/architecture.md) has the crate map.

## Documentation

| Document | Contents |
|---|---|
| [`docs/architecture.md`](docs/architecture.md) | Crates, cells, hooks, server, subagents, workflows |
| [`docs/settings.md`](docs/settings.md) | `config.toml`, cells, credentials, client files |
| [`docs/cli.md`](docs/cli.md) | Command-line reference |
| [`docs/insights.md`](docs/insights.md) | Session history, traces and token waste |
| [`docs/cheatsheet.md`](docs/cheatsheet.md) | TUI keys and slash commands |
| [`docs/workflows.md`](docs/workflows.md) | Workflows and tasks in the TUI, writing a workflow |
| [`docs/extensions.md`](docs/extensions.md) | Cells and ACLP hooks |
| [`docs/tui-interfaces.md`](docs/tui-interfaces.md), [`docs/themes.md`](docs/themes.md) | The TUI's screen contract, palette and terminal tiers |
| [`docs/troubleshooting.md`](docs/troubleshooting.md) | FAQ |
| [`docs/benchmarks.md`](docs/benchmarks.md) | Frame budgets and prompt size |
| [`docs/upstream.md`](docs/upstream.md) | Relationship to OpenCode v2 |
| [`AGENTS.md`](AGENTS.md) | Rules for agents changing this repository |

## Development

```sh
cargo build -p plasma-cli -p plasma-tui
target/debug/plasma                            # finds plasma-tui next to itself
./script/gate                                  # fmt, clippy, build, tests
python3 -I script/smoke/plasma-rust-smoke.py   # PTY smoke against a mock provider
```

The desktop GUI lives in [superaligned-to/plasma-gui](https://github.com/superaligned-to/plasma-gui).

## Security

- The server binds `127.0.0.1` and requires HTTP basic auth. Its address and password reach the TUI on stdin, never argv, and the registration file `server.json` is mode 0600 and removed on exit.
- Writes and shell commands ask unless a rule in `config.toml` or an "allow always" grant allows them; `deny` always wins. Paths outside the project root always ask.
- API keys come from environment variables or `~/.local/share/plasma/credentials/` and are never logged. The ChatGPT token file is mode 0600.
- No telemetry and no update checks. Only the providers you configure are contacted.
