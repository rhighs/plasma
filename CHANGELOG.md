# Changelog

All notable changes to Plasma. Generated from conventional commits with `git cliff -o CHANGELOG.md`.

## [Unreleased]

- **cli/kernel:** Remove `plasma trust` and the project config trust gate; project `.plasma/config.toml` MCP servers, `[web]` settings, and skills now apply automatically, and existing `~/.plasma/trusted` files are ignored.

- **store/kernel/cli:** Remove native checkout memory (`local_memory`, `memory` tool, `--private` flag) and leftover `TaskInfo.team_id` field; legacy `memory` keys in `config.toml` are ignored.
- **tools/kernel/tui/cli:** Remove the permission system (`[[rule]]`, `--ask`/`--yolo`, `/settings` permission mode, permission overlays, and allow/deny/ask evaluation); Plasma executes tool calls directly. Legacy `yolo` and `[[rule]]` keys in `config.toml` are ignored.
- **tui:** Anchor an animated 3D plasma orb at the top of the viewport in both inline and fullscreen modes.
- **tui:** Give background shell commands distinct visual treatment (`$` prompt, activity bar, `bg` badge) and a live scrollable output stream viewer (`ShellView`) on click or Enter.
- **tui:** Stream inline responses progressively without clipping long output and show readable multi-line shell commands.
- **tui:** Restore and improve the status-bar host resource monitor (`cpu`, `ram`, `disk`) using `statvfs`, `/proc`, and macOS `vm_stat`/`ps` with pressure-colored micro-meters.
- **cli:** Add explicit foreground `plasma update` with `stable` and `dev` channels, SHA-256 verification, and `--source` local checkout installs.
- **provider:** List only supported reasoning efforts for GPT-5.2 Pro and its dated snapshot while keeping the built-in Chat fallback cap.
- **tui:** Distinguish unreported child token usage from zero and preserve newer usage/task status when delayed snapshots arrive.
- **tui:** Retry rejected prompts with the current delivery mode while preserving edited drafts.
- **kernel:** Cancel background shell commands when deleting their local session, even if they detach during deletion.
- **skills:** Load `SKILL.md` directories across personal, command, plugin, and project roots with live transcript loading status.

## [0.2.0] - 2026-11-16

### Features

- **architecture:** Single foreground `plasma` binary with in-process kernel, plain append-only JSONL event store (`store/sessions/*.jsonl`), and pure `AppState` TUI reducer.
- **cli:** Foreground one-shot `plasma run` and `plasma ask` (`--max-chars`, `--json-schema`, `--worktree`, `--json`).
- **mcp:** Native MCP client supporting MCP `2026-07-28` and `initialize` fallbacks, stdio and streamable HTTP transports, OAuth PKCE login, `${file:PATH}` secrets, live `/mcp` management, and Codex/OpenCode config import.
- **skills:** Claude Code-compatible `SKILL.md` discovery, template expansion, inline shell snippets, `allowed-tools`, and optional model-invocable `skill` tool.
- **kernel:** Automatic and manual (`/compact`) context compaction, tool-output clearing, read-before-edit guards, atomic file writes, external file change reminders, and exponential retry backoff.
- **kernel:** Parallel read-only tools, background shell tasks with 5 MB log caps, blocking `wait`, and bounded task completion notifications.
- **provider:** Built-in presets and custom `[providers.<name>]` gateways across Anthropic Messages, OpenAI Chat Completions, and OpenAI Responses with per-model reasoning effort discovery.
- **tui:** Compact grouped tool runs, click-to-expand tool output and diffs, content-only fullscreen mouse selection, collapsed long pastes, fuzzy `/` and `@` popups, `/goal` loop, `/search`, `/questions` inbox, and Console palette across `truecolor`/`256`/`16`/`mono` and `blocks`/`ascii` tiers.

## [0.1.0] - 2026-11-09

### Features

- Initial all-Rust workspace replacing the upstream TypeScript implementation (`plasma-store`, `plasma-provider`, `plasma-tools`, `plasma-mcp`, `plasma-kernel`, `plasma-protocol`, `plasma-tui-core`, `plasma-tui`, `plasma-cli`).
- Layered `.plasma/` configuration with explicit `plasma trust` for project allow rules and MCP servers, `SYSTEM.md`/`APPEND.md`/`AGENTS.md` prompt assembly, and `web_fetch`/`web_search` tools.
- Subagents with durable task snapshots, concurrency caps, and restart recovery.
