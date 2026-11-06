# CLI reference

```text
plasma [directory] [-c] [-s <id>] [--prompt <text>] [--standalone | --server <url>] [--print-logs]
```

| Flag | Description |
|---|---|
| `directory` | Project to open (default: the current directory). |
| `-c`, `--continue` | Continue the last session. |
| `-s`, `--session <id>` | Continue a specific session. |
| `--prompt <text>` | Start with this prompt. |
| `--standalone` | Run a private server that exits with the TUI, instead of the background service. |
| `--server <url>` | Connect to a server at this URL (uses `PLASMA_PASSWORD`). |
| `--print-logs` | Print logs to stderr (server logs need `--standalone`). |
| `--help`, `--version` | Help, and the build version (`<version>+<commit>`). |

"Server flags" below means `--standalone` and `--server <url>`.

| Subcommand | Description |
|---|---|
| `plasma run [message…]` | Headless run. Flags: `-c`, `-s <id>`, `--fork`, `-m provider/model[#variant]`, `--agent`, `--format default\|json`, `-f <file>` (repeatable), `--title`, `--thinking`, `--auto`, server flags. |
| `plasma serve` | API server only. `--hostname` (default `127.0.0.1`), `--port` (default random), `--cors <origin>`, `--service`, `--stdio`. |
| `plasma service start\|stop\|restart\|status` | Manage the background server. |
| `plasma service get [key]`, `set <key> <value>`, `unset <key>` | Service config: `hostname`, `port`, `password`, `cors`, `env`. `set`/`unset` stop the service first. |
| `plasma models` | List available models. |
| `plasma auth list\|login\|logout\|switch` | Manage provider and integration accounts. `login [target] [--method] [--answer k=v]`. |
| `plasma mcp list\|add\|auth\|logout` | Manage MCP servers. `add <name> [-- command…] [--url] [--header k=v] [--env k=v] [--global]`. |
| `plasma skills install\|list\|remove` | Aliases `add`, `ls`, `rm`. `install <source> [-g] [-s name…] [-y] [--force]`. |
| `plasma plugin list\|add\|check\|update\|remove` | Manage server plugins. |
| `plasma session list [-n N] [--format table\|json]` | Top-level sessions in this project, newest first. |
| `plasma session rename <id> <title>` | Rename a session. |
| `plasma session delete <id>` | Delete a session and its children. |
| `plasma session prune --older-than <days> [--archived] [--dry-run]` | Delete old sessions across all projects. |
| `plasma session export [id] [--sanitize]`, `session import <file\|url> [--directory]` | Export or import a session as JSON. |
| `plasma db vacuum` | Reclaim database space. Stop the service and close every TUI first. |
| `plasma reload` | Reload configuration on the running server. |
| `plasma api <operationId \| METHOD path>` | Call the running server. `-d <body>`, `-H name:value`, `--param k=v`. |
| `plasma debug agents\|config\|paths [name]` | Show loaded agents, config sources, or global paths. |
