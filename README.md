# ocl

A lean, TUI-first coding agent: the OpenCode v2 runtime, its local server, and its terminal UI — nothing else.

It is an internal fork of [OpenCode v2](https://github.com/anomalyco/opencode). The desktop and web apps, hosted services, installers, auto-updater, localization and upstream repository automation are gone; the TUI is the product. See [docs/upstream.md](docs/upstream.md) for what was removed and how upstream changes are evaluated.

## Install

Requires [Bun](https://bun.sh) 1.4.2+ (the version is pinned in `package.json`).

```sh
git clone <this repo> ocl && cd ocl
./install.sh
```

`install.sh` installs dependencies, builds the `ocl` binary for your machine, and links it to `~/.local/bin/ocl`. Rebuild after pulling with `bun run build`; every build gets its own version (`0.1.0+<commit>`), so the next `ocl` launch replaces the background server still running the previous build. Remove the link with `bun run unlink` (data stays in `~/.local/share/ocl`).

The installed binary (channel `stable`) and source runs (`bun run dev`, channel `local`) keep separate databases, background servers and ports, so you can work on ocl with ocl.

No account, hosted service or network access is needed beyond the model providers you configure. Nothing contacts Anomaly/OpenCode infrastructure: there are no update checks and no telemetry. OTLP export happens only if you set `OTEL_EXPORTER_OTLP_ENDPOINT`; the models.dev catalog is refreshed only if you set `OPENCODE_MODELS_FETCH=1` (a bundled snapshot is used otherwise).

## Run

```sh
ocl                  # TUI in the current directory
ocl path/to/project  # TUI in another directory
ocl -c               # continue the last session
ocl run "prompt"     # one headless run
ocl serve            # API server only
```

Configuration is compatible with OpenCode: project `opencode.json` / `.opencode/` directories work as before. Global config and data live under `~/.config/ocl` and `~/.local/share/ocl`, so an installed upstream `opencode` keeps its own database. To reuse an existing global OpenCode config, symlink it: `ln -s ~/.config/opencode ~/.config/ocl`.

## Terminal notes

TUI settings live in `~/.config/ocl/cli.json` and in the Settings dialog (`/settings`).

- **Clipboard.** Locally, copies go to the system clipboard. Over SSH, or when no system clipboard is reachable, the TUI can only send an OSC 52 sequence to the terminal, which never acknowledges it. The TUI says "Copied" only when the system clipboard was written or the terminal reported OSC 52 support; otherwise it shows a warning. In tmux, forward OSC 52 with `set -g set-clipboard on`. In browser terminals that drop OSC 52, `"mouse": false` hands selection back to the terminal.
- **Newlines.** Enter submits. Ctrl+J and Alt+Enter always insert a newline; Shift+Enter and Ctrl+Enter do so where the terminal reports them, through the Kitty keyboard protocol or xterm's modifyOtherKeys. Terminals that send a bare Enter for Shift+Enter (GNOME Terminal/VTE, Terminal.app, tmux without extended keys) submit instead; in tmux 3.2+ run `set -s extended-keys on`. Rebind with `keybinds` `input.submit` / `input.newline`.
- **Kitty keyboard protocol.** Requested by default. If a terminal accepts it but then misreports keys (for example Shift+Enter submitting), set `"terminal": { "kitty_keyboard": false }` or use Settings → Kitty keyboard. The change applies immediately; the modifyOtherKeys fallback is negotiated at the next start.

## Long sessions

The transcript loads recent history first and pages older messages in on demand. `/search` (`<leader>f`; the leader is Ctrl+X) searches prompts, replies and tool output across the whole session, marks the match in the transcript, and F3 / Shift+F3 step through matches after the dialog closes. `/timeline` (`<leader>g`) lists every prompt, and `<leader>[` / `<leader>]` jump to the previous or next prompt.

## Architecture

```
TUI (packages/tui)  ──  client (packages/client)  ──HTTP/SSE──  server (packages/server)  ──  core (packages/core)
```

The TUI is a client; the server owns sessions and runtime state; core holds sessions, agents, tools, permissions, MCP, providers and storage. See [docs/architecture.md](docs/architecture.md).

## Develop

```sh
bun install
bun run dev              # CLI + TUI from source
bun run dev:vite         # TUI with hot reload
bun run check            # lint + typecheck
cd packages/core && bun run test   # tests run per package, never from the root
```

Repository conventions for humans and agents are in [AGENTS.md](AGENTS.md). Benchmarks and their baselines are in [docs/benchmarks.md](docs/benchmarks.md); upstream issues mined for this fork and their status are in [docs/issues.md](docs/issues.md).

## What was removed on purpose

Desktop (Electron) and web apps, the shared web UI, Console/Enterprise/Stats hosted products, the marketing site and Storybook, the embedding SDK and Cloudflare workerd runtime, the ACP editor protocol, npm/Homebrew/AUR/Nix/Docker/curl distribution and the auto-updater, translated READMEs, GitHub issue/PR bots, and the OpenCode Console provider. Details: [docs/upstream.md](docs/upstream.md).
