# Extensions

Plasma extends in two ways: model providers configured in `~/.plasma/config.toml`, and external tools connected through the Model Context Protocol (MCP).

## Providers

Sixteen presets ship compiled into the binary: `anthropic`, `chatgpt`, `openai`, `openrouter`, `opencode`, `opencode-go`, `deepseek`, `groq`, `mistral`, `xai`, `together`, `cerebras`, `fireworks`, `ollama`, `lmstudio`, and `openai-compatible`. None touch the network until you configure or connect them.

Add custom OpenAI- or Anthropic-compatible gateways or override built-in presets under `[providers.<name>]` in user-level `~/.plasma/config.toml` (or run `/connect custom` in the TUI without restarting). Each entry sets a wire (`openai-chat`, `openai-responses`, or `anthropic`), a `base_url`, an auth source, and optional model limits, pricing, and headers. Invalid entries report the exact file path at startup. See [settings](settings.md#providers) and [architecture](architecture.md#providers-rust).

## MCP servers

Configure `[mcp.<name>]` tables in `config.toml` to launch stdio servers (`command`, `args`, `env`, `cwd`) or connect to streamable HTTP endpoints (`url`, `headers`). Discovered tools appear to the model as `mcp__<server>__<tool>`, require permission approval by default, and add their schemas to the prompt prefix (measured by `plasma doctor`).

Manage servers with `plasma mcp` from the shell or `/mcp` inside the TUI without hand-editing TOML. Edits made through `/mcp` apply live to the running process, where you can also connect, disconnect, or import servers from `codex` and `opencode`.

Plasma negotiates MCP `2026-07-28` first and falls back to `initialize` revisions (`2025-11-25` down to `2025-03-26`) for older servers. Remote servers returning HTTP `401` authenticate via OAuth PKCE with `plasma mcp login <name>` (or `l` in `/mcp`). MCP resources, prompts, sampling, elicitation, roots, and tasks are unsupported. See [settings](settings.md#mcp-servers) and [architecture](architecture.md#mcp-rust).
