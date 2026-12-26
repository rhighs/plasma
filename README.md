<p align="center">
  <img alt="Plasma" src="assets/logo.png" width="148">
</p>

<p align="center">
  <b>Plasma</b><br>
  Terminal-first coding agent written in Rust.
</p>

<p align="center">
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

## Install

Prebuilt binaries for macOS, GNU libc Linux, and Android ([Termux](docs/termux.md)) (musl Linux: build from source with [Rust](https://rustup.rs)):

```sh
curl -fsSL https://raw.githubusercontent.com/rhighs/plasma/main/install.sh | sh
```

Rolling builds from `main`:

```sh
curl -fsSL https://raw.githubusercontent.com/rhighs/plasma/main/install.sh | PLASMA_CHANNEL=dev sh
```

From source:

```sh
git clone https://github.com/rhighs/plasma && cd plasma && ./install.sh
```

Installs to `~/.local/share/plasma/bin` with a symlink at `~/.local/bin/plasma` (`$PREFIX/bin/plasma` on Termux; override with `XDG_DATA_HOME`, `PLASMA_INSTALL_DIR`, or `PLASMA_BIN_DIR`).

## Quickstart

```sh
plasma
/connect
```

Or authenticate from the shell with `plasma login <provider>`. Sessions, credentials, and logs live in `~/.local/share/plasma`.

`web_search` queries Exa (`mcp.exa.ai`) by default; disable with `[web.search] provider = "none"` in `~/.plasma/config.toml`.

```sh
plasma -c
plasma --session <id>
plasma doctor
plasma run "Summarize the changes in this checkout"
plasma ask "What does this project do?"
```

`plasma run` streams output and saves a session; `plasma ask` prints only the final reply. In the TUI: `esc` interrupts, `ctrl+c` clears the draft, `!` enters shell mode, `& cmd` starts a background shell.

## Modalities

### Docker sandbox

`plasma sandbox --temp` runs file edits and shell commands in a temporary Alpine container while provider traffic stays on the host.

<p align="center"><img src="docs/media/sandbox.gif" alt="Plasma Docker sandbox session" width="920"></p>

### Resource governor and `/goal`

`[resources]` queues commands under CPU and memory caps with foreground priority; `/goal` loops until `GOAL COMPLETE`.

<p align="center"><img src="docs/media/governor.gif" alt="Plasma resource governor and /goal loop" width="920"></p>

### Parallel subagents and team board

Subagents run in parallel and coordinate via `board`; `Down` then `Enter` opens a child transcript (`Esc` returns).

<p align="center"><img src="docs/media/swarm.gif" alt="Plasma parallel subagents and team board" width="920"></p>

## Configure a project

```sh
plasma init
plasma config
```

Settings layer from `~/.plasma/` to `.plasma/config.toml`. Project config applies MCP servers, `[web]`, skills, and prompt files; `[providers]`, `[resources]`, `[sandbox]`, and `[tui]` stay global. Tool calls run without permission prompts; see [settings](docs/settings.md).

## Memory

Plasma works with [Superaligned](https://github.com/superaligned-to/superaligned), one memory you can share with Claude Code, Codex and Cursor. It runs on your own machine:

```bash
superaligned connect plasma
```

## Documentation

- [CLI reference](docs/cli.md)
- [ACP server](docs/acp.md)
- [Local model gateway](docs/serve.md)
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

```sh
cargo test --workspace
ast-grep scan -c .ast-grep/sgconfig.yml --no-ignore hidden
```

See [AGENTS.md](AGENTS.md) for repository rules.

## Community

- [GitHub Discussions](https://github.com/rhighs/plasma/discussions)
- [GitHub Issues](https://github.com/rhighs/plasma/issues)
- [Security advisories](https://github.com/rhighs/plasma/security/advisories/new)

## License

MIT licensed. See [LICENSE](LICENSE).
