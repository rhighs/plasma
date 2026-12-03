<p align="center">
  <img alt="Plasma" src="assets/logo.png" width="148">
</p>

<p align="center">
  <b>Plasma</b><br>
  A terminal-first coding agent written in Rust.<br>
  Read and edit code, run shell commands, and run subagents in one local process.
</p>

<p align="center">
  <a href="https://github.com/rhighs/plasma/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/rhighs/plasma/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/rhighs/plasma/releases"><img alt="Release" src="https://img.shields.io/github/v/release/rhighs/plasma?include_prereleases&label=release&sort=semver"></a>
  <a href="https://github.com/rhighs/plasma"><img alt="License" src="https://img.shields.io/crates/l/MIT?label=license"></a>
  <a href="https://github.com/rhighs/plasma"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.93-orange"></a>
</p>

<p align="center">
  <a href="#see-plasma-in-action">Demos</a> |
  <a href="#install">Install</a> |
  <a href="docs/cheatsheet.md">Keys &amp; commands</a> |
  <a href="docs/settings.md">Settings</a> |
  <a href="docs/architecture.md">Architecture</a>
</p>

<p align="center">
  <a href="https://github.com/rhighs/plasma/discussions">
    <img alt="Discussions" src="https://img.shields.io/badge/discussions-open-3fb950">
  </a>
  <a href="https://github.com/rhighs/plasma/issues">
    <img alt="Issues" src="https://img.shields.io/github/issues/rhighs/plasma?label=issues">
  </a>
</p>

## See Plasma in action

**Inspect a tool call.** Ask which port the server uses, then press `Ctrl+O` to expand the file read. You can see the exact line behind the answer: `port = 8080`.

![Plasma opens server.toml and shows the port setting before answering](assets/demo/file-read.gif)

[Still screenshot](assets/demo/file-read.png) · [Terminal recording](assets/demo/file-read.cast)

**Follow parallel work.** Open `/tasks` to see one agent reviewing the rollback guide while another checks the smoke tests. Select a task and press `Enter` to inspect it.

![Plasma's task inspector showing the rollback review and smoke-test check both running](assets/demo/parallel.png)

[Terminal recording](assets/demo/parallel.cast). Both demos use the real Plasma UI with scripted replies from a local replay provider. From a clone, play them in your terminal with [asciinema](https://asciinema.org/):

```sh
asciinema play assets/demo/file-read.cast
asciinema play assets/demo/parallel.cast
```

## Why Plasma

- **Terminal-first UI.** Run fullscreen or inline with keyboard navigation, live host stats, expandable tool output, and a live viewer for background shell logs.
- **Bring your own model.** Connect Anthropic (Claude Pro/Max OAuth or API key), OpenAI, a ChatGPT subscription, OpenRouter, or any OpenAI-compatible server. Local models over Ollama or LM Studio too.
- **Parallel subagents.** Delegate tasks to child sessions and inspect or stop them from the prompt.
- **Local sessions.** Conversations, tool output, and token counts are stored in plain JSONL files on disk so you can reopen any session later.
- **MCP &amp; ACP v2 native.** Connect stdio/HTTP MCP servers (with OAuth and import from Codex or OpenCode), or run `plasma acp` as a foreground Agent Client Protocol v2 server for editors like Zed.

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

Start Plasma inside a repository and connect a model when prompted:

```sh
plasma
/connect
```

`/connect` walks you through a Claude or ChatGPT subscription (OAuth) or a provider API key; you can also run `plasma login <provider>` from the shell. Sessions, credentials, and logs persist locally under `~/.local/share/plasma`.

The built-in `web_search` tool sends search queries to Exa (`mcp.exa.ai`) by default; disable it with `[web.search] provider = "none"` in `~/.plasma/config.toml`.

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

On macOS, ask Plasma to watch something: “Check the local build every minute and investigate if it fails.” The agent can start a monitor, see what it is watching, or stop it. A changed result pings the same conversation. Checks continue after you quit, but Plasma waits until you reopen that conversation before acting. The footer under the prompt shows its monitors alongside background commands.

## Configure a project

Settings layer from `~/.plasma/` down to your working directory. Project `.plasma/config.toml` MCP servers, `[web]` settings, skills, and prompt files apply automatically; `[providers]`, `[tui]`, and `[update]` stay in `~/.plasma/config.toml`.

```sh
plasma init
plasma config
```

Plasma runs tool calls automatically without permission prompts. See [settings](docs/settings.md) for prompt files, skills, providers, and MCP servers.

## Documentation

- [CLI reference](docs/cli.md)
- [ACP v2 server](docs/acp.md)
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

## Contributing

PRs welcome. Run the tests before pushing — they cover the crates a change reaches and their dependents, not the whole workspace:

```sh
script/affected test --worktree
```

For bigger changes, open an issue first so we can agree on the shape. Keep it fast, lightweight and minimal — see [AGENTS.md](AGENTS.md) for the house rules.

## Community

- **Questions & ideas:** [GitHub Discussions](https://github.com/rhighs/plasma/discussions)
- **Bug reports:** [GitHub Issues](https://github.com/rhighs/plasma/issues)
- **Security:** private disclosure via [security advisories](https://github.com/rhighs/plasma/security/advisories/new)

## License

MIT licensed. See [LICENSE](LICENSE).
