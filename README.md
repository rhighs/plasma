# plasma

plasma is a terminal coding agent written in Rust. It can read and edit files, run commands, start subagents and workflows, and store sessions locally.

## Install

Install Rust with [rustup](https://rustup.rs), then build and install plasma:

```sh
git clone https://github.com/superaligned-to/plasma
cd plasma
./install.sh
```

The installer builds `plasma` and `plasma-tui` and links `plasma` into `~/.local/bin`.

## Run

Configure a model provider using an API key, a ChatGPT subscription, or a local OpenAI-compatible server. For example:

```sh
cd ~/code/my-project
export ANTHROPIC_API_KEY=...
plasma
```

```sh
plasma login chatgpt   # use a ChatGPT subscription
plasma -c              # continue the last session
plasma doctor          # show paths, providers, the default model and the server
plasma stop            # stop the background server (see below)
```

`plasma` is a client of a background server that keeps running when you exit the TUI, so turns, subagents and workflows continue; the next `plasma` reattaches. The server reads its config when it starts: after changing config, MCP servers, keys or reinstalling, run `plasma stop`, then `plasma`.

In the TUI, `ctrl+c` interrupts a running turn, `ctrl+w` opens workflows, and `!` on an empty draft toggles shell mode. See the [cheatsheet](docs/cheatsheet.md) for keys and commands.

## Configure

Settings are read from `~/.plasma/` and `.plasma/` directories along the path to the working directory. Project allow rules apply only after the project is trusted; ask and deny rules still apply.

```sh
plasma init            # create .plasma/config.toml here
plasma trust           # trust this project's allow rules
plasma config          # show effective settings
plasma config --prompt # print the system prompt
```

See [settings](docs/settings.md) for models, provider cells, permissions, prompt files and configuration locations.

## Session history

```sh
plasma sessions
plasma trace last
plasma insights --since 7d
```

These commands also accept `--json`. See [insights](docs/insights.md) for details.

## Documentation

- [Architecture](docs/architecture.md)
- [Settings](docs/settings.md)
- [CLI reference](docs/cli.md)
- [Insights](docs/insights.md)
- [Workflows](docs/workflows.md)
- [TUI cheatsheet](docs/cheatsheet.md)
- [Benchmarks](docs/benchmarks.md)
- [Troubleshooting](docs/troubleshooting.md)
- [Upstream](docs/upstream.md)
- [Agent instructions](AGENTS.md)

## Development

```sh
cargo build -p plasma-cli -p plasma-tui
target/debug/plasma                            # finds plasma-tui next to itself
cargo test -p plasma-tui                       # run tests for the changed crate
```
