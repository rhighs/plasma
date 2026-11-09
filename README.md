![plasma, the harness that builds itself](docs/assets/banner.jpg)

# plasma

plasma is a small, fast terminal coding agent written in Rust. It reads and edits code, runs commands, starts subagents and workflows, and keeps every session in a local event log. It also reads its own past sessions to find where it wastes tokens, and proposes changes to its own prompts and code.

macOS and Linux, x64 and arm64.

## Principles

- **Small.** Two binaries, `plasma` and `plasma-tui`, and no runtime to install. The first request for an empty project is about 1k tokens of system prompt and tool schemas, and a test fails the build if it grows past 2.5k.
- **Fast.** On the author's Mac, `plasma --version` returns in 4 ms, the server answers in under 30 ms, and an idle session uses 11 MB of memory.
- **One language.** Kernel, server, tools, providers, workflows and the terminal UI are all Rust. There is no Node, Bun or Python at runtime.
- **Plain files.** Settings are TOML and Markdown in `.plasma/` folders, so a coding agent can configure plasma as easily as you can.
- **Local.** Sessions live in SQLite on your machine. No account, no telemetry, no update checks. Only the providers you configure are contacted.

## Install

You need Rust from [rustup](https://rustup.rs) and a model: an API key, a ChatGPT subscription, or a local OpenAI-compatible server.

```sh
git clone https://github.com/superaligned-to/plasma
cd plasma
./install.sh        # builds both binaries, links plasma into ~/.local/bin
```

## Run

```sh
cd ~/code/my-project
export ANTHROPIC_API_KEY=...     # or OPENAI_API_KEY, OPENROUTER_API_KEY, ...
plasma
```

```sh
plasma login chatgpt             # use a ChatGPT subscription instead of a key
plasma -c                        # continue the last session
plasma doctor                    # paths, providers, credentials, default model
```

In the TUI, `ctrl+c` interrupts the turn, `ctrl+w` opens workflows, and `!cmd` runs a shell command.

## Configure

Every `.plasma/` folder from `~/.plasma` down to the working directory is a layer. Inner layers win.

```text
~/.plasma/config.toml            model = "anthropic/claude-sonnet-4-5"
~/.plasma/APPEND.md              "Answer briefly."
~/code/app/.plasma/config.toml   [[rule]] tool = "shell"  pattern = "cargo test*"  action = "allow"
~/code/app/.plasma/SYSTEM.md     replaces the built-in system prompt for this project
~/code/app/.plasma/agents/       subagent definitions (Markdown with frontmatter)
~/code/app/.plasma/workflows/    workflow scripts
```

```sh
plasma init                      # create .plasma/config.toml here
plasma trust                     # let this project's allow rules apply
plasma config                    # show the layers in effect
plasma config --prompt           # print the exact system prompt
```

A project's allow rules only apply after `plasma trust`, so a cloned repository cannot approve its own shell commands. Deny and ask rules always apply.

Any OpenAI-compatible endpoint is a provider cell: put a `cell.toml` in `~/.config/plasma/cells/<name>/`. See [settings](docs/settings.md).

## The harness that builds itself

plasma is built with plasma. The goal is a harness that gets cheaper and better from its own use, and the first half of that loop exists today:

```sh
plasma sessions                  # past sessions: steps, tokens, cost, outcome
plasma trace last                # each step and tool call with sizes and timings
plasma insights --since 7d       # repeated calls, oversized outputs, prompt overhead, cache hits
```

Each command takes `--json`. The built-in `harness-optimizer` subagent runs them, reads the active prompt layers and, inside this repository, the harness's own prompt and tool code, then proposes edits ranked by tokens saved. It applies only the edits you approve. See [insights](docs/insights.md).

The second half is **cells**: small modules the harness loads, runs and retires while you work, and writes for itself when it notices a repeated cost, such as the same file read three times or a test suite printing 40 KB on every run. Today the only cells are providers. Tool and hook cells, and the step that writes them from what `insights` finds, are planned and not built yet.

## How it works

```text
plasma-tui ──HTTP + SSE──▶ plasma-server ──▶ plasma-kernel ──▶ provider cells
                                                 │ tools · ACLP hooks · subagents · workflows
                                                 ▼
                                   SQLite event log (~/.local/share/plasma/kernel.db)
```

- One `plasma` process runs the kernel and a local server. A second `plasma` attaches to it.
- Each step is one model call. Tool calls run inside it, and the loop continues until the model stops calling tools. Prompts sent during a turn queue in order.
- Every fact is an event in the log, so sessions, subagent tasks and workflow runs survive interrupts, restarts and crashes.
- Kernel lifecycle points are [ACLP](https://github.com/superaligned-to/aclp) events, so an external server can observe, rewrite or deny model and tool calls.
- Subagents run in child sessions, in the foreground or background. Workflow scripts use the `agent`, `parallel`, `pipeline` and `phase` API on embedded QuickJS, with a journal so a resumed run never repeats finished work.

## Documentation

| Document | Contents |
|---|---|
| [architecture](docs/architecture.md) | Crates, cells, hooks, server, subagents, workflows |
| [settings](docs/settings.md) | `.plasma/` layers, trust, cells, credentials |
| [cli](docs/cli.md) | Command-line reference |
| [insights](docs/insights.md) | Session history, traces and token waste |
| [workflows](docs/workflows.md) | Running and writing workflows |
| [cheatsheet](docs/cheatsheet.md) | TUI keys and slash commands |
| [benchmarks](docs/benchmarks.md) | Frame budgets and prompt size |
| [troubleshooting](docs/troubleshooting.md) | Common problems |
| [upstream](docs/upstream.md) | Where plasma came from |
| [AGENTS.md](AGENTS.md) | Rules for agents changing this repository |

## Development

```sh
cargo build -p plasma-cli -p plasma-tui
target/debug/plasma                            # finds plasma-tui next to itself
cargo test -p <crate>                          # focused tests; CI runs the whole workspace
python3 -I script/smoke/plasma-rust-smoke.py   # terminal smoke test against a mock provider
```

## Security

- The server listens on `127.0.0.1` only and requires a password. The TUI receives it on stdin, never in arguments, and `server.json` is readable only by you.
- Writes and shell commands ask unless a rule or an "allow always" grant allows them. Deny always wins. Paths outside the project ask. Chained shell commands ask even when a prefix rule matches.
- API keys come from environment variables or `~/.local/share/plasma/credentials/` and are never logged.
