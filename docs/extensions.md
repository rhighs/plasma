# Extensions

Providers are configured in user-level `~/.plasma/config.toml`. MCP remains a native protocol giving the model outside tools.

## Providers

Built-in providers are compiled into the binary (`anthropic`, `openai`, `openai-compatible`, `gemini`, `openrouter`, `groq`, `deepseek`, `mistral`, `xai`, `ollama`, `lmstudio`, `chatgpt`). Custom providers and preset overrides live under `[providers.<name>]` in `~/.plasma/config.toml` and name a wire (`openai-chat`, `openai-responses` or `anthropic`), a base URL, an auth source and optional models, prices and headers. A malformed entry is an error that names the file. See [settings](settings.md#providers) and [architecture](architecture.md#providers-rust).

## MCP servers

`[mcp.<name>]` tables in `config.toml` start MCP servers, over stdio (`command`, `args`, `env`, `cwd`) or streamable HTTP (`url`, `headers`). Their tools reach the model as `mcp__<server>__<tool>`, ask before each call, and add their schemas to every request, which `plasma doctor` totals. `plasma mcp` and `/mcp` manage the configuration without hand-editing the file. Changes made in `/mcp` also apply to the current process. `/mcp` lists the servers and connects or disconnects one. It speaks MCP 2026-07-28 and the older `initialize` revisions; a remote server that needs OAuth logs in with `plasma mcp login <name>`; sampling, elicitation, roots and tasks are not supported. See [settings](settings.md#mcp-servers) and [architecture](architecture.md#mcp-rust).
