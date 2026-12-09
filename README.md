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

<p align="center"><img src="docs/media/host.gif" alt="Plasma interactive session" width="920"></p>

## Why Plasma

- **Stay in the terminal.** Fullscreen or inline. Every tool call has receipts.
- **Pick your model.** Claude, GPT, or the one on your laptop. Your call.
- **One agent? Cute.** Run a squad in parallel. Bench anyone mid-task.
- **Your disk, your history.** Sessions live on your disk as JSONL. `/resume` brings them back.
- **MCP tools. Zed over ACP v2.** Already built in.

## Install

Install the latest prebuilt binary on macOS or GNU libc-based Linux. musl Linux users can [build from source](https://rustup.rs) instead:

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

`install.sh` puts `plasma` in `~/.local/share/plasma/bin` and symlinks it into `~/.local/bin` by default. `XDG_DATA_HOME`, `PLASMA_INSTALL_DIR`, and `PLASMA_BIN_DIR` can change these locations; use the paths printed by the installer when uninstalling. Remove the `plasma` symlink and installed binary only; this does not remove user data under `~/.local/share/plasma` (or your configured data directory).

## Quickstart

Start Plasma inside a repository and connect a model when prompted:

```sh
plasma
/connect
```

`/connect` walks you through configuring a provider; you can also run `plasma login <provider>` from the shell. Sessions, credentials, and logs persist locally under `~/.local/share/plasma`.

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

## Modalities

### Docker sandbox

Run file edits and shell commands inside an isolated Alpine container (`plasma sandbox --temp`), while provider calls stay on the host and temporary containers are removed on exit.

<p align="center"><img src="docs/media/sandbox.gif" alt="Plasma Docker sandbox session" width="920"></p>

### Resource governor and `/goal`

Enable `[resources]` to queue concurrent commands under a fixed CPU and memory budget with foreground priority, paired with `/goal` autonomous continuation until verified `GOAL COMPLETE`.

<p align="center"><img src="docs/media/governor.gif" alt="Plasma resource governor and /goal loop" width="920"></p>

### Parallel subagents and team board

Spawn named background subagents that coordinate through the shared `board` tool, monitor live tokens and timings in the anchored tasks panel, and press `Down` then `Enter` to inspect a child transcript (`Esc` returns to the parent).

<p align="center"><img src="docs/media/swarm.gif" alt="Plasma parallel subagents and team board" width="920"></p>

## Configure a project

Settings layer from `~/.plasma/` down to your working directory. Project `.plasma/config.toml` MCP servers, `[web]` settings, skills, and prompt files apply automatically; `[providers]`, `[resources]`, `[sandbox]`, `[tui]`, and `[update]` stay in `~/.plasma/config.toml`.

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

PRs welcome. Run the workspace checks before pushing:

```sh
cargo test --workspace
ast-grep scan -c .ast-grep/sgconfig.yml --no-ignore hidden
```

For bigger changes, open an issue first so we can agree on the shape. Keep it fast, lightweight and minimal — see [AGENTS.md](AGENTS.md) for the house rules.

## Community

- **Questions & ideas:** [GitHub Discussions](https://github.com/rhighs/plasma/discussions)
- **Bug reports:** [GitHub Issues](https://github.com/rhighs/plasma/issues)
- **Security:** private disclosure via [security advisories](https://github.com/rhighs/plasma/security/advisories/new)

## License

MIT licensed. See [LICENSE](LICENSE).
