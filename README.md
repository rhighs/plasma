<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.png">
    <img alt="PLASMA: A coding agent for your terminal, over a dithered plasma field" src="assets/banner-light.png" width="100%">
  </picture>
</p>

<p align="center">
  <b>A terminal coding agent, written in Rust.</b><br>
  Read and edit code, run commands, and delegate to subagents and workflows.<br>
  Sessions stay local. Work keeps running when you close the terminal.
</p>

<p align="center">
  <a href="#quickstart">Quickstart</a> ·
  <a href="docs/cheatsheet.md">Keys & commands</a> ·
  <a href="docs/settings.md">Settings</a> ·
  <a href="docs/workflows.md">Workflows</a> ·
  <a href="docs/architecture.md">Architecture</a>
  <br>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
</p>

## Why Plasma

- **Terminal first.** Use inline or fullscreen mode, with keyboard navigation, themes and expandable tool output.
- **Work survives the UI.** A persistent background server runs turns, subagents and workflows. Exit the TUI and reattach later.
- **Choose your model.** Connect an API provider, a ChatGPT subscription or a local OpenAI-compatible server.
- **Delegate work.** Start subagents or run multi-step workflows without leaving the conversation.
- **Control tool access.** Allow, ask and deny rules govern commands and file access. Project allow rules need explicit trust.
- **Inspect what happened.** Sessions, tool results and model usage are stored locally, with trace and insights commands.

## Quickstart

Install Rust with [rustup](https://rustup.rs), then build and install Plasma:

```sh
git clone https://github.com/superaligned-to/plasma
cd plasma
./install.sh
```

The installer builds `plasma` and `plasma-tui` and links `plasma` into `~/.local/bin`. Make sure that directory is on your `PATH`.

Configure a provider and open your project. For example:

```sh
export ANTHROPIC_API_KEY=...
cd ~/code/my-project
plasma
```

Or run `plasma login chatgpt` to use a ChatGPT subscription. See [settings](docs/settings.md) for provider cells and local models.

```sh
plasma -c       # continue the last session
plasma doctor   # inspect paths, providers, the default model and the server
```

In the TUI, `esc` interrupts a running turn, `ctrl+c` clears the prompt, `ctrl+w` opens workflows, and `!` on an empty draft toggles shell mode. The [cheatsheet](docs/cheatsheet.md) lists keys and commands.

### A server that stays running

Closing the TUI does not stop the server or its work. The next `plasma` reattaches.

The server reads configuration when it starts. After changing settings, MCP servers or keys, or after reinstalling, restart it:

```sh
plasma stop
plasma
```

## Configure your project

Settings layer from `~/.plasma/` through `.plasma/` directories along the path to your working directory. Project allow rules apply only after you trust the project; ask and deny rules still apply.

```sh
plasma init            # create .plasma/config.toml here
plasma trust           # trust this project's allow rules
plasma config          # show effective settings
plasma config --prompt # print the system prompt
```

See [settings](docs/settings.md) for permissions, prompt files, MCP servers and configuration locations.

## Inspect your sessions

```sh
plasma sessions
plasma trace last
plasma insights --since 7d
```

All three accept `--json`. See [insights](docs/insights.md) for reporting semantics and examples.

## Documentation

- [CLI reference](docs/cli.md)
- [TUI cheatsheet](docs/cheatsheet.md)
- [Settings](docs/settings.md)
- [Workflows](docs/workflows.md)
- [Insights](docs/insights.md)
- [Architecture](docs/architecture.md)
- [Benchmarks](docs/benchmarks.md)
- [Troubleshooting](docs/troubleshooting.md)
- [Platforms (Linux, macOS, Windows)](docs/platforms.md)
- [Termux (Android)](docs/termux.md)
- [Releasing](docs/releasing.md)
- [Upstream](docs/upstream.md)
- [Agent instructions](AGENTS.md)

## Development

```sh
cargo build -p plasma-cli -p plasma-tui
target/debug/plasma            # finds plasma-tui next to itself
cargo test -p plasma-tui       # run tests for the changed crate
```

MIT licensed. See [LICENSE](LICENSE). Banner art generated with [Dithered](https://github.com/superaligned-to/dithered).
