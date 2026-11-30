<p align="center">
  <img alt="Plasma" src="assets/logo.png" width="148">
</p>

<p align="center">
  <b>Plasma</b><br>
  A fast, terminal-first coding agent written in Rust.<br>
  Read and edit code, run shell commands, and spin up subagents in one local process.
</p>

<p align="center">
  <a href="#quickstart">Quickstart</a> ·
  <a href="docs/cheatsheet.md">Keys &amp; commands</a> ·
  <a href="docs/settings.md">Settings</a> ·
  <a href="docs/architecture.md">Architecture</a>
  <br>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
</p>

## Why Plasma

- **Built for the terminal.** Run fullscreen or inline with keyboard navigation, live host stats, expandable tool output, and a dedicated viewer for background shell logs.
- **Bring your own model.** Connect Anthropic, OpenAI, a ChatGPT subscription, OpenRouter, or any local OpenAI-compatible server.
- **Parallel subagents.** Delegate tasks to child sessions and inspect or stop them from the prompt.
- **Explicit rules.** Control file writes, shell commands, and MCP tools with layered allow, ask, and deny rules. Project allow rules apply only after you trust the directory.
- **Local sessions.** Every conversation, tool output, and token count lives in plain JSONL files on disk so you can reopen any session later.

## Quickstart

Install Rust via [rustup](https://rustup.rs), then clone and install `plasma`:

```sh
git clone https://github.com/rhighs/plasma
cd plasma
./install.sh
```

`install.sh` compiles the binary and links it into `~/.local/bin`. Make sure `~/.local/bin` is on your `PATH`.

Export an API key and start Plasma inside a repository:

```sh
export ANTHROPIC_API_KEY=...
cd ~/code/my-project
plasma
```

Prefer a ChatGPT subscription instead? Run `plasma login chatgpt`. See [settings](docs/settings.md) for other providers, custom endpoints, and local servers.

```sh
plasma -c                 # continue the last session
plasma --session <id>     # reopen a saved session
plasma doctor             # inspect config, paths, and providers
plasma update             # pull the latest stable or dev build
```

Inside the TUI, press `esc` to interrupt a turn, `ctrl+c` to clear the draft, and `!` on an empty prompt to enter shell mode (`& cmd` starts a background shell). Full keybindings and slash commands live in the [cheatsheet](docs/cheatsheet.md).

### Run one prompt

```sh
plasma run "Summarize the changes in this checkout"
plasma ask "What does this project do?"
```

`plasma run` streams the response to stdout and records a resumable session. `plasma ask` prints only the final reply. Everything executes in the foreground process, so quitting stops active work. After editing config files or environment variables, restart `plasma` to pick up the changes.

## Configure your project

Config layers stack from `~/.plasma/` down through any `.plasma/` directories along the path to your working directory. Deny and ask rules always take effect; project allow rules and MCP servers wait for explicit trust.

```sh
plasma init            # create .plasma/config.toml here
plasma trust           # trust this project's allow rules and MCP servers
plasma config          # inspect effective settings
plasma config --prompt # print the assembled system prompt
```

YOLO mode is on by default (`--ask` or `plasma config set yolo false` switches to interactive permission prompts). See [settings](docs/settings.md) for permission patterns, prompt files, skills, and MCP configuration.

## Documentation

- [CLI reference](docs/cli.md)
- [TUI cheatsheet](docs/cheatsheet.md)
- [Terminal interface](docs/tui-interfaces.md)
- [Settings](docs/settings.md)
- [MCP servers](docs/settings.md#mcp-servers)
- [Themes &amp; terminal tiers](docs/themes.md)
- [Architecture](docs/architecture.md)
- [Benchmarks](docs/benchmarks.md)
- [Troubleshooting](docs/troubleshooting.md)
- [Platforms (Linux, macOS, Windows)](docs/platforms.md)
- [Termux (Android)](docs/termux.md)
- [Releasing](docs/releasing.md)
- [Upstream history](docs/upstream.md)
- [Agent instructions](AGENTS.md)

## Development

```sh
cargo build --locked -p plasma-cli --bin plasma
script/affected test --worktree
script/tui-drive/agent-enter-test.sh
```

MIT licensed. See [LICENSE](LICENSE).
