<p align="center">
  <img alt="Plasma" src="assets/logo.png" width="148">
</p>

<p align="center">
  <b>Plasma</b><br>
  A terminal-first coding agent written in Rust.<br>
  Read and edit code, run shell commands, and run subagents in one local process.
</p>

<p align="center">
  <a href="#install">Install</a> |
  <a href="docs/cheatsheet.md">Keys &amp; commands</a> |
  <a href="docs/settings.md">Settings</a> |
  <a href="docs/architecture.md">Architecture</a>
</p>

## Why Plasma

- **Terminal-first UI.** Run fullscreen or inline with keyboard navigation, live host stats, expandable tool output, and a live viewer for background shell logs.
- **Bring your own model.** Connect Anthropic, OpenAI, a ChatGPT subscription, OpenRouter, or any OpenAI-compatible server.
- **Parallel subagents.** Delegate tasks to child sessions and inspect or stop them from the prompt.
- **Explicit rules.** Control file writes, shell commands, and MCP tools with layered allow, ask, and deny rules. Project allow rules apply only after you trust the directory.
- **Local sessions.** Conversations, tool output, and token counts are stored in plain JSONL files on disk so you can reopen any session later.

## Install

Install the latest prebuilt binary on macOS or Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/rhighs/plasma/main/install.sh | sh
```

Track rolling builds from `main`:

```sh
curl -fsSL https://raw.githubusercontent.com/rhighs/plasma/main/install.sh | PLASMA_CHANNEL=dev sh
```

Or build from source with [Rust](https://rustup.rs):

```sh
git clone https://github.com/rhighs/plasma && cd plasma && ./install.sh
```

`install.sh` puts `plasma` in `~/.local/share/plasma/bin` and symlinks it into `~/.local/bin`. Make sure `~/.local/bin` is on your `PATH`. Uninstall by removing `~/.local/bin/plasma` and `~/.local/share/plasma/bin/plasma`.

## Quickstart

Set an API key and start Plasma inside a repository:

```sh
export ANTHROPIC_API_KEY=...
plasma
```

Or sign in with a ChatGPT subscription:

```sh
plasma login chatgpt
```

Sessions, credentials, and logs persist locally under `~/.local/share/plasma`. The built-in `web_search` tool sends search queries to Exa (`mcp.exa.ai`) by default; disable it with `[web.search] provider = "none"` in `~/.plasma/config.toml`.

Common commands:

```sh
plasma -c
plasma --session <id>
plasma doctor
plasma update
```

Run a single prompt from the shell:

```sh
plasma run "Summarize the changes in this checkout"
plasma ask "What does this project do?"
```

`plasma run` streams the answer and saves a resumable session; `plasma ask` prints only the final reply. Inside the TUI, press `esc` to interrupt, `ctrl+c` to clear the draft, and `!` on an empty prompt for shell mode (`& cmd` starts a background shell).

## Configure a project

Settings layer from `~/.plasma/` down to your working directory. Project `.plasma/config.toml` MCP servers, `[web]` settings, skills, and prompt files apply automatically; `[providers]`, `[tui]`, and `[update]` stay in `~/.plasma/config.toml`.

```sh
plasma init
plasma config
```

Plasma runs tool calls automatically without permission prompts. See [settings](docs/settings.md) for prompt files, skills, providers, and MCP servers.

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
script/affected test --worktree
```

MIT licensed. See [LICENSE](LICENSE).
