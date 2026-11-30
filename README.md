<div align="center">
  <br>
  <img alt="Plasma orb" src="assets/logo.png" width="132">
  <br><br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/hero-wordmark-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/hero-wordmark-light.svg">
    <img alt="PLASMA - The zero-friction Rust coding agent for your terminal" src="assets/hero-wordmark-light.svg" width="840">
  </picture>
</div>

```sh
curl -fsSL https://raw.githubusercontent.com/rhighs/plasma/main/install.sh | sh
```

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/works-with-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/works-with-light.svg">
    <img alt="Works with Anthropic, OpenAI, ChatGPT OAuth, OpenRouter, DeepSeek, Ollama, MCP, macOS, Linux, Windows, Termux, tmux, Ghostty, Kitty, iTerm2" src="assets/works-with-light.svg" width="840">
  </picture>
  <p>
    <a href="#preview">Preview</a> &nbsp;·&nbsp;
    <a href="#footprint">Footprint</a> &nbsp;·&nbsp;
    <a href="#install">Install</a> &nbsp;·&nbsp;
    <a href="#quickstart">Quickstart</a> &nbsp;·&nbsp;
    <a href="#docs">Docs</a>
  </p>
</div>

<br>

<a id="preview"></a>
<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/tui-showcase-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/tui-showcase-light.svg">
    <img alt="Plasma terminal UI preview" src="assets/tui-showcase-light.svg" width="880">
  </picture>
</div>

<br>

<a id="footprint"></a>
<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/metrics-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/metrics-light.svg">
    <img alt="Measured Plasma footprint: 0.40 ms frame CPU p50, 11 MiB idle RSS, 0 idle repaints, 1,244 prompt tokens" src="assets/metrics-light.svg" width="880">
  </picture>
  <p><sub>Measured on Apple M4 (release profile) and verified by <code>cargo test -p plasma-tui --test idle</code> and <code>cargo test -p plasma-kernel --test prompt</code>. See <a href="docs/benchmarks.md">benchmarks</a>.</sub></p>
</div>

<br>

<table>
  <tr>
    <td width="50%" valign="top">
      <strong>Direct execution, no permission popups</strong><br>
      File edits, search, shell commands, web fetch, and MCP tools run straight away. Read-before-edit checks and atomic writes protect files without stopping your flow.
    </td>
    <td width="50%" valign="top">
      <strong>One binary, zero daemon</strong><br>
      The TUI, <code>plasma run</code>, and <code>plasma ask</code> run the kernel in-process. No background service, no localhost port, no Node or Python runtime.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>Parallel subagents &amp; live background shells</strong><br>
      Spawn child agents with a shared message board, or detach long-running commands with <code>! &amp; cmd</code> and watch their live output stream in <code>ShellView</code>.
    </td>
    <td width="50%" valign="top">
      <strong>Native MCP &amp; skills</strong><br>
      Connect stdio or streamable HTTP MCP servers with OAuth PKCE and Codex/OpenCode config import, plus Claude Code-compatible <code>SKILL.md</code> slash commands.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>Plain JSONL session logs</strong><br>
      Every turn, tool call, and token count writes to append-only JSONL under <code>~/.local/share/plasma/store/</code>. Reopen any session with <code>plasma -c</code>.
    </td>
    <td width="50%" valign="top">
      <strong>Built for real terminals</strong><br>
      Fullscreen or <code>--inline</code> native scrollback, <code>truecolor</code>/<code>256</code>/<code>16</code>/<code>mono</code> (<code>NO_COLOR</code>) and ASCII tiers, clickable OSC 8 links, and live host <code>cpu</code>/<code>ram</code>/<code>disk</code> meters.
    </td>
  </tr>
</table>

## Install

Install the latest release on macOS or Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/rhighs/plasma/main/install.sh | sh
```

Track rolling builds from `main`:

```sh
curl -fsSL https://raw.githubusercontent.com/rhighs/plasma/main/install.sh | PLASMA_CHANNEL=dev sh
```

Build from source with [Rust](https://rustup.rs):

```sh
git clone https://github.com/rhighs/plasma && cd plasma && ./install.sh
```

`install.sh` installs `plasma` to `~/.local/share/plasma/bin` and symlinks `~/.local/bin/plasma`. Make sure `~/.local/bin` is on your `PATH`. Uninstall by removing both paths.

## Quickstart

Export a provider key and open Plasma in a repository:

```sh
export ANTHROPIC_API_KEY=...
plasma
```

Or sign in with OAuth (Claude Pro/Max or ChatGPT):

```sh
plasma login anthropic
plasma login chatgpt
```

Daily commands:

```sh
plasma -c
plasma --inline
plasma --session <id>
plasma doctor
plasma update
```

Run headless one-shot prompts from scripts or pipes:

```sh
plasma run "Fix the failing clippy lints in this repo"
plasma ask --max-chars 200 "What does this project do?"
git diff | plasma ask "Write a one-line commit title"
```

`plasma run` streams progress and prints a `plasma -s <id>` resume line; `plasma ask` prints only the final answer in an archived session.

## Project config

Settings layer from `~/.plasma/config.toml` down to `<repo>/.plasma/config.toml`. Project-level `[mcp]` and `[web]` entries load only after you explicitly trust the checkout so cloned repos cannot spawn commands on startup.

```sh
plasma init
plasma trust
plasma config
plasma mcp list
```

The built-in `web_search` tool queries Exa's keyless endpoint (`mcp.exa.ai`) by default; disable it with `[web.search] provider = "none"` in `~/.plasma/config.toml`.

<a id="docs"></a>

<details>
<summary><strong>Essential keys &amp; slash commands</strong></summary>

<br>

| Key / Command | Action |
| --- | --- |
| `enter` / `alt+enter` | Submit draft / insert newline |
| `esc` | Close overlay, interrupt running turn, or return to parent session |
| `!` (empty draft) | Shell mode (`& cmd` launches a background shell task) |
| `ctrl+o` | Expand or collapse tool output and diffs |
| `ctrl+a` / `/tasks` | Focus running subagents and background shells (`enter` opens `ShellView`) |
| `ctrl+s` / `/sessions` | Browse and switch local sessions |
| `ctrl+t` / `/models` | Switch model or reasoning effort (`/effort`) |
| `ctrl+x t` | Toggle reasoning visibility for the current session |
| `/mcp` | Add, edit, import, OAuth-login, or reload MCP servers live |
| `/goal <text>` | Run a self-continuing goal loop until done and verified |

Full table in [docs/cheatsheet.md](docs/cheatsheet.md).

</details>

<details>
<summary><strong>Documentation</strong></summary>

<br>

- [CLI reference](docs/cli.md)
- [TUI cheatsheet](docs/cheatsheet.md)
- [Terminal interface](docs/tui-interfaces.md)
- [Settings &amp; MCP servers](docs/settings.md)
- [Themes &amp; terminal tiers](docs/themes.md)
- [Architecture](docs/architecture.md)
- [Benchmarks](docs/benchmarks.md)
- [Troubleshooting](docs/troubleshooting.md)
- [Platforms (Linux, macOS, Windows)](docs/platforms.md)
- [Termux (Android)](docs/termux.md)
- [Releasing](docs/releasing.md)
- [Upstream history](docs/upstream.md)
- [Agent instructions](AGENTS.md)

</details>

## Development

```sh
script/affected test --worktree
```

MIT licensed. See [LICENSE](LICENSE).
