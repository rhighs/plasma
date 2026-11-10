# Extensions

Plasma has two extension points: cells and ACLP hooks. Neither loads code into the process. MCP is native for now and moves into a cell later.

## Cells

A cell is the plugin unit. Today every cell is a provider: a built-in preset compiled into the binary, or an installed `~/.config/plasma/cells/<name>/cell.toml` that names a wire (`openai-chat`, `openai-responses` or `anthropic`), a base URL, an auth source and optional models, prices and headers. An installed cell replaces a built-in of the same name; a malformed `cell.toml` is an error that names the file. See [settings](settings.md#cells) and [architecture](architecture.md#provider-cells-rust).

Planned, not built: tool and hook cells as executables that speak JSON-RPC over stdio, so a cell can be written in any language without linking into `plasma`.

## ACLP servers

The kernel emits its lifecycle as [ACLP](https://github.com/superaligned-to/aclp) standard events through `aclp-rs`. At the boundaries where the kernel waits (input, model request, tool call, permission), request hooks run in order: a deny stops the action, a rewrite of tool arguments is what runs, and appended context reaches the model. An ACLP endpoint that fails or times out follows its `on_error` policy: unset, it denies only a tool call or a permission and lets a prompt or model call go on. Notification hooks run through a bounded queue and count drops. Only real decisions are stored, as `hook.decision` events with their actor.

Native policies (the session title) use the same hook interface. ACLP servers are `[[aclp]]` entries in the `.plasma/config.toml` layers ([settings](settings.md#aclp-servers)); `plasma aclp add <name> <url>` discovers the server's events through `/.well-known/aclp` and registers plasma with it, and `/aclp` lists them live and is interactive: `a` adds (events come from discovery when left blank, a token is an environment variable name or `@file:PATH`), `d` deletes, `t` tests, `e` or space enables or disables, enter shows what one did this session. With Endurance logged in on this machine, `/aclp` and `plasma aclp endurance` add it in one step. The transcript shows what a server changed as a one-row strip, `→ aclp(<name>) ...`, drawn in the injection hue: a denial (in the failed tone), appended context, rewritten tool arguments and permission answers. Click a strip, or expand all, to see the injected text or the arguments before and after; notification-only servers and no-ops stay hidden, and failed deliveries show as one dim strip per burst. Text plasma adds on its own (file change reminders, MCP tool changes, the continuation after an output limit) shows the same way as `→ plasma injected: ...`, never as your prompt. `/aclp recent` prints the session's decisions whole. [Architecture](architecture.md#kernel-hooks-and-aclp-rust) lists which ACLP events the kernel emits.

Not supported: the ACLP stdio binding (a server run as a child process) and OAuth login. Servers use the HTTP binding, loopback or `https://`, with an optional bearer token from the environment (`token_env`) or from a mode 0600 file (`token_file`).

## MCP servers

`[mcp.<name>]` tables in `config.toml` start MCP servers, over stdio (`command`, `args`, `env`, `cwd`) or streamable HTTP (`url`, `headers`). Their tools reach the model as `mcp__<server>__<tool>`, ask before each call, and add their schemas to every request, which `plasma doctor` totals. `plasma mcp` and `/mcp` add, edit, remove and import them without editing the file; a change applies to the running server at once. `/mcp` lists the servers and connects or disconnects one. It speaks MCP 2026-07-28 and the older `initialize` revisions; a remote server that needs OAuth logs in with `plasma mcp login <name>`; sampling, elicitation, roots and tasks are not supported. MCP is built into the kernel today; the plan is to lift it into a cell that brings its own `/mcp` command, so the list and toggle live behind the same narrow `Servers` interface. See [settings](settings.md#mcp-servers) and [architecture](architecture.md#mcp-rust).
