# Settings

Settings are TOML files. `plasma` reads `config.toml` and the cells directory; the terminal client reads `[tui]` from `~/.plasma/config.toml` and keeps its own `state.toml`.

| File | Read by | Written by |
|---|---|---|
| `~/.plasma/config.toml`, `<dir>/.plasma/config.toml` | `plasma`, and `plasma-tui` (`[tui]` of `~/.plasma/config.toml`) | You, and `plasma init` |
| `~/.config/plasma/cells/<name>/cell.toml` | `plasma` | You |
| `~/.local/share/plasma/credentials/` | `plasma` | You, and `plasma login` |
| `~/.local/state/plasma/state.toml` | `plasma-tui` | `plasma-tui` |
| `~/.local/share/plasma/log/tui.log` | You | `plasma-tui` |
| `~/.local/share/plasma/kernel.db`, `server.toml` | `plasma` | `plasma` |

`XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `XDG_STATE_HOME` replace the `~/.config`, `~/.local/share` and `~/.local/state` bases.

## `config.toml`

```toml
model = "anthropic/claude-sonnet-5-5"   # default <cell>/<model>; PLASMA_MODEL wins
effort = "high"                         # a level of your model (default high); /effort lists them
prompt_suggestions = false              # opt into a separate model call after a reply
fast = false                            # GPT priority tier for new sessions; /fast toggles one session

[wording]
register = "casual"                      # casual, neutral or formal; tone, not accuracy
detail = "short"                         # short, normal or detailed; amount of explanation

[cache]
warm = false                            # keep an idle session's Anthropic prompt cache alive with cheap pings
interval = "auto"                       # "auto" (4m for the 5m cache) or 45s, 4m, 1h
duration = "30m"                        # stop pinging after this much idle time

[compaction]
buffer = 33000                          # context kept free before compacting: tokens, or "20%" of the window
# at = "80%"                            # or compact once this much of the window is filled, 50% to 95%; wins over buffer

[agents]
max_concurrent = 16                     # subagents running at once across all sessions; default unlimited

[resources]
enabled = true                          # false turns the low disk and memory warnings off
disk_min_free = "10GiB"                 # a size with a unit or a percentage; default 10GiB or 5% of the volume, whichever is smaller
memory_min_available = "10%"            # default 10% of physical memory

[[rule]]
tool = "shell"
pattern = "cargo test*"
action = "allow"                        # allow, ask or deny

[[rule]]
tool = "write"
pattern = "secrets/**"
action = "deny"

[[aclp]]                                # an ACLP server; see below
name = "style"
url = "http://127.0.0.1:8787/events"
events = ["input.submitted"]
delivery = "request"                    # request (blocks, may inject or deny) or notification
```

`effort` is the reasoning effort of every model call. It is a label, not a fixed set: each model has its own levels (see Cells), and a label the model lacks is clamped to the nearest lower one it has; a model with no levels gets none. `/effort` in the TUI overrides it for one session (the session model becomes `<cell>/<model>#<effort>`). Unknown keys are an error.

`fast` asks OpenAI for the priority processing tier (`service_tier = "priority"`): lower latency at a higher price, and a ChatGPT subscription spends its usage faster. It is sent only on the Responses wire (the `chatgpt` and `openai` cells, and gateway cells with `wire = "openai-responses"`) and for `gpt-*` models on a chat-wire cell; no other model or wire gets it, and a model that lacks it just runs normally. `fast = true` makes new sessions start with it on. `/fast [on|off]` sets it for one session (stored as the session's `fast` metadata, so it survives a restart) and the status line shows `fast` while it is on. A gateway must forward `service_tier` for it to take effect; compaction summaries never use it.

Rules are evaluated deny > ask > allow; reads are allowed and everything else asks by default, and a path outside the project root always asks. Global rules are read at server start. Project rules and their trust status are read from each session's directory when resolving tool permissions, not inherited from the server's launch directory. Project rule and trust edits apply at the next permission check without restarting the server. "Allow always" in a permission prompt adds a grant for the session or the project; grants are stored in the database, not in this file. A session inherits the session grants of the sessions it descends from, so a subagent runs a call its parent already allowed always without asking again; grants are exact (`tool` plus subject, such as one shell command or one file path), and a call nothing in the chain covers still asks in the session that runs it.

A deny or ask rule on `shell` also matches each command a line may run, not only the whole string. The line is split on `;`, `&`, `|`, newlines, parentheses and backticks.

- `$(...)` bodies count.
- The `&` of `2>&1` and `&>` does not split.
- The line is split twice, once plainly and once quote-aware, so a quoted `&` cannot hide a command (`FOO="a&b" git push`).
- The stricter result wins.

Each part is tried whole and again with its leading `VAR=value` assignments, redirects (`>log`, `2>&1`) and keywords such as `then` and `{` dropped. After a wrapper (`sudo`, `doas`, `env`, `time`, `command`, `exec`, `builtin`, `nohup`, `timeout`, `nice`, `ionice`, `setsid`, `stdbuf`, `xargs`, `watch`, `find ... -exec`) each of the next 8 words (32 after `find`) may start the command, so `sudo -u root git push`, `timeout 5 git push` and `env FOO=1 git push` match `git push*`, and `xargs rm` matches `rm *`. The string a shell runs (`sh`, `bash`, `zsh`, `dash`, `ksh`, `fish`, `eval`, `su -c`, `watch`) is unquoted and checked as a command line of its own, up to 4 levels deep, so `bash -lc 'git push'` and `eval "ls; git push"` match. A command name is also tried without its directory, quotes and backslashes (`/usr/bin/git`, `\git`, `'git'`, `g\it`), and the line is tried again with `\`-newline joins removed and runs of spaces and tabs collapsed, so `git  push` and `git \<newline> push` match `git push*`. `deny shell "git push*"` therefore denies all of these, in YOLO mode too, and `ask shell "git push*"` asks for them even when `allow shell *` matches the whole command (a deny in any part still beats an ask). YOLO skips asks as before. A line over 1 MiB, with more than 64 skipped words in one part, nested more than 4 levels, or too long to scan within a fixed budget, is not skipped: it takes the strictest deny or ask rule that exists for `shell`, so a deny rule refuses it.

This is a guardrail, not a sandbox. Matching is textual. A rule can match text that only looks like a command: a quoted separator still splits (`echo "ok; git push"` matches `git push*`) and after a wrapper any of the next words may be taken for the command (`timeout 5 echo git push` matches too); text that merely mentions a command after `echo`, `grep` or `git commit -m` does not. Not looked into: a string piped to a shell (`echo git push | sh`), scripts, aliases, variables and substitutions that build a command, `ssh host cmd`, a quoted subcommand (`git "push"`), and options between a command and its subcommand, so `git -C dir push` needs its own pattern such as `git * push*` next to `git push*`. A rule without a trailing `*` does not match a command with extra arguments or redirects. An allow rule still matches only the whole command, and one other than `*` asks for a chained command. A command you type yourself with `!` (or `&` for a background task) in shell mode runs on your authority: it is not checked against any rule, deny rules included.

`prompt_suggestions` is off by default and can only be enabled in `~/.plasma/config.toml`. When enabled, after a successful top-level reply Plasma asks the session's model for one short next prompt. The extra call may cost money and sends recent conversation text, up to 12 snippets of actual prompts from other sessions, and the first 4 KiB of your global `~/.plasma/APPEND.md`. It does not include attachment bodies, tool results, or synthetic prompts. Press Tab on the suggestion to fill an empty draft; edit it or clear it before sending as usual. Suggestions aren't saved or replayed, and no suggestion is shown if the model declines or fails.

### Wording

`[wording]` controls chat language, not code or exact quotations. The default is casual and short: everyday words, the result and what is left, without routine test inventories or repeated recaps. Formal still uses plain words; detailed adds explanation. Facts, warnings and unfinished work must stay visible. A request in chat can ask for a different style.

Set it without editing a file:

```sh
plasma config set wording.register casual
plasma config set wording.detail short
```

These commands write your global `~/.plasma/config.toml`. A project can override them in its `.plasma/config.toml`. Layers merge each field separately, so a project can change detail without changing tone. Changes apply on the next turn, without restarting the server. Invalid values fail with the file name instead of silently using a default. `plasma config` shows the active pair; `plasma config --prompt` shows the small `# Wording` section sent to the model. This is prompt guidance, not a second model rewriting answers. `APPEND.md` and explicit project instructions can still override it.

### Web

`web_fetch` is always available and asks once per host (the rule subject is the host, for example `tool = "web_fetch"`, `pattern = "docs.rs"`). It sends `Accept: text/markdown`, converts HTML to markdown, returns at most `max_chars` (default 20,000) of the page and wraps it as untrusted content. `selector` (tag, `.class`, `#id`, descendants, commas), `grep` (regex, case-insensitive, 2 lines of context) and `offset` read part of a page; pages are cached for 15 minutes. `github.com` blob, issue, pull request and repository URLs are read through `raw.githubusercontent.com` and the GitHub API (`GITHUB_TOKEN` is used when set). Loopback, private, link-local and metadata addresses are refused after DNS resolution on every redirect hop, redirects are followed by hand (10 at most), and the download stops at 5 MB.

`web_search` works with no setup: by default it asks Exa's hosted search (`mcp.exa.ai`, no key, a free rate limit). **Search queries are sent to that service**; no page content is, and `web_fetch` never uses it. It is allowed without asking, returns a title, URL and short snippet per result (5 by default, 10 at most) and never fetches pages. `EXA_API_KEY` raises the rate limit (sent as the `x-api-key` header, never logged). Set `provider = "none"` to remove the tool, or pick another backend; a rule such as `tool = "web_search"`, `pattern = "exa"`, `action = "ask"` or `"deny"` still applies. When the free tier is exhausted the tool says so and what to set.

```toml
[web]
allow_private = false        # true lets web_fetch reach localhost and private networks

[web.search]
provider = "exa"             # exa (default, no key), brave, tavily, searxng or none (no web_search)
key_env = "BRAVE_API_KEY"    # env var holding the key; else the file credentials/web-search; exa needs none
url = "http://localhost:8080"   # required for searxng; overrides the endpoint of the others
```

`[web]` is read only from `~/.plasma` and trusted layers, so a cloned repository cannot point search at its own server or open the private network. The innermost layer's `allow_private` and `[web.search]` win. A missing key (brave, tavily), an unknown provider or a searxng without `url` is an error at startup. `plasma config` and `plasma doctor` print a `web` line with the active search.

`[cache] warm = true` keeps an idle session's prompt cache alive. After a turn whose last request hit the Anthropic cache, the server replays that exact request every `interval` (`auto` is the 5-minute cache's TTL minus a minute, so 4 minutes) until `duration` of idle time has passed, reading only until the provider reports its cached input and then dropping the stream. A ping is a step of its own marked `warming`: its cost counts in the session totals and `plasma insights`, but it never reaches the transcript or the history, and a new prompt, deleting the session or shutting the server down cancels it. It applies only to the Anthropic wire (other wires cache automatically), never to a request that did not use the cache, and is off when the cache outlasts `duration`. Each ping bills the cached prefix at the cache-read rate, so leave it off unless idle gaps are shorter than the TTL and the prefix is large. Layers merge key by key; the innermost wins.

`[agents] max_concurrent` caps the child sessions (subagents and workflow `agent()` calls) that run at once across every session; the default is no limit. A positive integer; the innermost layer wins, `0` fails at startup naming the file, and it applies when the server starts. A child past the cap waits in order of start, its task reads `pending`, and it begins as soon as another child ends. It never fails, and cancelling it ends it without a turn. Foreground, detached and `run_in_background` children all count. `plasma config` shows the active limit.

`[resources]` warns the agent and you when disk space or memory runs low. The monitor runs in the persistent server (`plasma serve`, which `plasma` starts) and samples every 30 seconds.

- It samples free space on the volume of its data dir and on each distinct volume of a running session's directory.
- It samples available memory (`MemAvailable` on Linux; free, inactive and speculative pages from `vm_stat` on macOS; other systems report none).
- A reading that fails is skipped.
- A resource is low when it falls below its threshold and stays low until it recovers above the threshold times 1.2.

`disk_min_free` and `memory_min_available` take a byte size with a unit (`"5GiB"`, `"500MB"`) or a percentage of the volume or of physical memory (`"5%"`). `B` is one byte; `KB`, `MB`, `GB`, `TB` are powers of 1000 and `KiB`, `MiB`, `GiB`, `TiB` powers of 1024. Layers merge key by key, the innermost wins, and a bad value fails at startup naming the file and the key. Settings apply when the server starts.

When a resource enters low, every session before its next model call, and every turn that starts while it is low, reads one short synthetic message. It says what is low with its numbers, then tells the agent to stop parallel builds and spawning agents, delete regenerable artifacts it created, and ask you before deleting anything else.

- A session reads it once per episode. It is told again only if the free amount falls to half of what it was at the last warning, or after the resource recovers and drops again.
- Subagents get it too.
- It is recorded in the session log like any other synthetic message, so history and replay keep it, and the transcript shows it as a `plasma injected` strip.
- The base system prompt does not change.

The status line shows the low resource; see [TUI interfaces](tui-interfaces.md).

`[compaction] buffer` is the context that must stay free below the model's window: a step whose input would leave less than that compacts. It is a token count (`30000`) or a percentage of the window (`"20%"`, 1% to 90%), so one setting fits small and large windows. The default is 33,000 tokens (a 20,000-token output reserve plus a 13,000 margin). A value that is neither a count nor a percentage fails at startup naming the file.

`[compaction] at` states the same trigger from the other side: the percentage of the model's context window that is filled when a step compacts, `"50%"` to `"95%"` (a bare number, `"40%"` or `"100%"` fails at startup naming the file and `[compaction] at`). It wins over `buffer` when both are set. Unset, the `buffer` default applies: 33,000 tokens kept free, which is 83.5% of a 200k window. The status line's context percentage and the trigger both use the model's window, so the `│` mark sits where `at` says. `/settings` has a `compact at` row (60, 70, 80, 85, 90, 95) that writes `at` to `config.toml` through `compaction.settings.set` and applies from the next step, with no restart.

## YOLO mode

Launch `plasma --yolo` or `plasma serve --yolo` to bypass tool permission prompts, including access outside the project root and ask rules. This allows the agent to execute commands and change files without confirmation; use it only in an environment you trust. Deny rules, tool safety checks, and interactive questions still apply. YOLO can also be enabled with `yolo = true` in `~/.plasma/config.toml`; it is rejected in project settings. The launch flag enables it for one launch. It applies to the whole server and all its clients. A client refuses to attach if its requested mode differs from the existing server; stop that server to change modes.

## Project settings: `.plasma/`

Every `.plasma/` folder from `~/.plasma` down to the working directory is a layer, read outermost first. `~/.plasma` applies everywhere; a `.plasma/` in `~/code`, then in `~/code/app`, then in `~/code/app/web` each stack on top. `plasma init` creates `.plasma/config.toml` in the current directory with every option commented out (run it in `~` for the global layer). The project root is the innermost directory below `~` that holds a `.plasma/`, else the working directory; its `AGENTS.md` and `.git` are the ones used. A `.plasma/` owned by another user (for example `/tmp/.plasma`) is skipped.

A cloned repository can ship a `.plasma/`, so allow rules and `[[aclp]]` servers apply only from `~/.plasma` and from trusted layers (an ACLP server sees every prompt and tool call); deny and ask rules always apply. `plasma trust` adds the project root to `~/.plasma/trusted` (one absolute directory per line), which trusts the `.plasma/` in that directory; `plasma trust --list` prints the list.

| File in a layer | Effect |
|---|---|
| `config.toml` | `model` and `effort`: the innermost wins (`PLASMA_MODEL` beats all). `[[rule]]`: rules from every layer add up. `[mcp.<name>]`: servers from `~/.plasma` and trusted layers; a trusted inner table replaces an outer one of the same name. `[[aclp]]`: servers from `~/.plasma` and trusted layers; a trusted inner one replaces an outer one of the same `name`. Untrusted entries stay visible but cannot replace trusted servers, even with `enabled = false`. When both have the same name, name-only config commands refuse to guess; edit the intended file shown by `plasma aclp list --json` or `plasma mcp list --json`. |
| `SYSTEM.md` | Replaces the built-in system prompt; the innermost wins. |
| `APPEND.md` | Appended to the system prompt; every layer's, outermost first. |
| `agents/*.md` | Agent definitions; an inner file replaces an outer one with the same name. |
| `workflows/*.js` | Workflow scripts; an inner file replaces an outer one with the same name. |

The system prompt is the innermost `SYSTEM.md` or the built-in prompt, the configured wording section, the environment block, the project root's `AGENTS.md`, every `APPEND.md` outermost first, then the session id. Files are inlined verbatim and re-read on every turn, so edits apply to the next prompt without a restart.

`plasma config` lists the project root, the model, the rule count, every layer with the files it holds and whether it is trusted (with the number of allow rules ignored), and the first-request size. `plasma config --prompt` prints the exact system prompt a new session would get.

## ACLP servers

An `[[aclp]]` entry binds one [ACLP](https://github.com/superaligned-to/aclp) server to the kernel's lifecycle events. Keys:

| Key | Meaning |
|---|---|
| `name` | Required. Letters, digits, `-`, `_`, `.`; names the server in the transcript, `/aclp` and decisions. |
| `url` | Required. `http://` on loopback, or `https://`. No credentials in the URL. |
| `event` / `events` | The events it takes: `input.submitted`, `model.requested`, `tool.requested`, `permission.requested` (guarded), plus any other event plasma emits (`tool.finished`, `run.finished`, `session.started`, ...). |
| `delivery` | `request` (default): the kernel waits, up to `deadline_ms`, and the reply may deny, rewrite tool arguments, append context or answer a permission. Only guarded events. `notification`: fire and forget. |
| `deadline_ms` | Default `2000`. A request that fails or misses it follows `on_error`. |
| `on_error` | `allow` or `deny`: what a request that fails, errors or misses `deadline_ms` does to the event. Unset, `tool.requested` and `permission.requested` deny and every other event (`input.submitted`, `model.requested`) goes on as if the server said nothing, so a crashed server never blocks a prompt. The failure still counts in `/aclp` and shows as a dim strip. `plasma aclp add --on-error` writes it. |
| `version` | The endpoint's contract version, recorded on decisions. Default `"1"`. |
| `enabled` | Default `true`. |
| `token_env` | Name of an environment variable holding the bearer token. ACLP forbids keeping credentials in configuration, so there is no token key. A missing variable is a startup error: a request hook that silently went away would stop guarding. |
| `token_file` | Path of a mode 0600 file holding the bearer token (`~/` is your home), instead of `token_env`. The file holds the token; the config holds only its path. |

One entry has one `delivery`, so a server that answers some events as requests and takes others as notifications, such as a local memory server on loopback (no token needed), is registered twice:

```sh
plasma aclp add memory http://127.0.0.1:8788/aclp --event input.submitted --delivery request --global
plasma aclp add memory-observe http://127.0.0.1:8788/aclp --event session.started --event session.ended --event tool.finished --delivery notification --global
plasma aclp test memory
```

`memory` is a request entry: the kernel waits for its reply to `input.submitted`, and the context it returns reaches the model for that prompt. `memory-observe` is a notification entry for events the server only takes as notifications; asking for `--delivery request` on one of those (for example `session.started`) is refused with `request delivery needs a blocking boundary`. Notifications are acknowledged on admission only (HTTP 202), which does not say the server stored anything. `plasma aclp test <name>` reads `/.well-known/aclp` and runs the handshake against the running server.

A malformed entry is an error naming the file. `plasma aclp` edits the file without touching other text, and `/aclp enable|disable` applies changes to a running server; other edits apply after `plasma stop` and `plasma`. See [extensions](extensions.md#aclp-servers) and the [CLI reference](cli.md).

## MCP servers

```toml
[mcp.github]                                   # streamable HTTP
url = "https://api.githubcopilot.com/mcp/"
headers = { Authorization = "Bearer ${GITHUB_TOKEN}" }

[mcp.files]                                    # stdio
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "."]
env = { LOG = "off" }
cwd = "."                                      # default: where plasma started
tools = ["read_text_file", "list_directory"]   # optional allowlist
timeout_s = 60                                 # per call; default 60
enabled = true                                 # false removes an outer layer's server

[[rule]]
tool = "mcp"
pattern = "mcp__github__*"
action = "allow"
```

A server has either `command` or `url`. Server names cannot contain `__`, the tool-name separator, or end in `_`, even when disabled, so two servers never share a tool name; single inner underscores are allowed. A server started with such a name by other means shows as failed. Upstream tool names are unchanged. `${NAME}` in `env` and `headers` values reads the environment, and an unset variable is an error that names the server. `${file:PATH}` reads a secret file instead (`~/` is your home): it must be a regular file only you can read (mode 0600), else the server is refused with a message naming it; the value is the file's trimmed contents. A project layer that has not been trusted never reads a file. `plasma mcp add` and the `/mcp` form write that reference for you and keep what you type in `<data>/credentials`, so a secret never reaches `config.toml`. A server is a command to run, so tables apply only from `~/.plasma` and from trusted layers; `plasma config` counts the ones it ignored. Servers connect in the background; `plasma doctor` lists each with its tool count and the prompt tokens its tools add to every request. MCP tools ask by default; rules match `tool = "mcp"` and the pattern runs over `mcp__<server>__<tool>`. Plasma speaks MCP 2026-07-28 and falls back to the `initialize` revisions (2025-11-25, 2025-06-18, 2025-03-26) for a server that does not answer `server/discover`; `plasma doctor` shows the revision each server negotiated. Not supported: resources, prompts, sampling, roots, elicitation and tasks.

A remote server that answers 401 with a `WWW-Authenticate` challenge is listed as `needs auth`. `plasma mcp login <name>` (or `l` in `/mcp`, or `/mcp login <name>`) finds the server's authorization server from its protected-resource metadata, registers plasma as a public client, opens the browser on the authorization page and waits on a loopback port for the redirect (PKCE S256; the server then connects). The server must offer dynamic client registration. Tokens are bound to the exact configured endpoint URL and the discovered resource; changing the URL or loading an older login without that binding requires logging in again. Tokens are saved under `<data>/credentials/mcp-oauth-<name>.toml` (mode 0600) and refresh themselves, one refresh at a time within a process; a refresh that loses to another plasma process adopts the tokens that process saved; a temporary failure of the token endpoint keeps the login, a rejected refresh token returns the server to `needs auth`. `plasma mcp logout <name>` (or `x` in `/mcp`) forgets the tokens. A server whose `headers` already set `Authorization` never uses OAuth. Without a running server, `plasma mcp login` runs the flow in its own process and the tokens are picked up on the next start.

A turn waits at most 2 seconds for servers that are still connecting, so quick ones reach the first request and slow ones join a later turn. When tools joined or left since the session last looked (a server connected, disconnected or changed its list), the next request starts with one synthetic message naming them. There is one connection per server for the whole plasma server process, shared by every session and project, so there is no `pool` setting.

`/mcp` is interactive: enter connects or disconnects, `a` adds a server (a form: name, url or command, header or env lines `NAME=value`, `NAME=${VAR}` or `NAME=@file:PATH`, and where to write it, ending with the line it will write), `e` edits one, `d` deletes (y confirms), `i` imports from Codex, opencode and Endurance with a checklist, `l` logs in to a server that needs auth, `x` logs out, `r` rereads. With no servers it offers add, import and, when `~/.config/endurance/config.json` exists, one-key Endurance. Changes apply to the running server at once. It lists every configured server: connected, starting, failed or disabled, where it runs (`stdio <command>` or the URL host, never arguments, headers or environment), its tool count and the prompt tokens its tools add to every request, and the reason when it failed or is switched off. A server with `enabled = false` or from an untrusted project is listed as disabled with what to do. Enter on a row disconnects or reconnects that server for this process: a disconnect kills a stdio child and drops its tools from the next request, and a reconnect starts it again. A server that fails to start is also noted once in the transcript (`mcp <name>: failed to start: <reason>`). Changes to `[mcp.<name>]` apply when plasma restarts (`plasma stop`, then `plasma`).

## Stems

A stem is a scheduled agent: a markdown file `~/.plasma/stems/<name>.md` (`<name>` is `a-z`, `0-9` and `-`) that the persistent server runs on its own. Each run is an ordinary session in the stem's `dir`, titled `stem:<name>` and tagged in its metadata, so it appears in `/sessions`, `plasma trace` and `plasma insights`.

```markdown
---
description: Summarise yesterday's commits
schedule: 0 9 * * 1-5
model: varco/glm-5.3-flash#low
dir: ~/repos/plasma
check: git log --since=yesterday --oneline | head -20 | grep .
---
Read the commits listed in the check output and append a three-line summary to your memory file.
```

Frontmatter keys (an unknown key makes the file an error that names it):

| Key | Meaning |
| --- | --- |
| `description` | One line shown in lists. |
| `schedule` | Five cron fields (minute hour day month weekday) in local time: `*`, `a`, `a-b`, `*/n`, `a-b/n` and lists. When both day and weekday are set, either matches. Absent, with no `watch` or `git`, means manual runs only; a run that is due fires once even if the server was off. |
| `model` | `<cell>/<model>#<effort>`; the server's default when absent. `m` in `/stem`, `stem_update` and the API refuse a model that is not configured; a file that names one anyway makes its scheduled runs end as `skipped` with the reason. |
| `dir` | Absolute or `~` path the run works in; defaults to your home. |
| `enabled` | `false` pauses the stem. `plasma stem pause` and `resume` edit this line. |
| `watch` | Comma-separated globs relative to `dir` (`src/**/*.rs`, `*.toml`; `*` stays within one folder, `**` crosses them). The stem runs once a matching file has changed and held still for one 15 s tick; the first message names up to ten changed paths. Folders `.git`, `node_modules`, `target` and `.venv` are skipped, and at most 5,000 files at depth 8 are looked at. Changes made while the stem itself runs never trigger another run. |
| `git` | `true` runs the stem when a new commit lands on the `HEAD` of the repository at `dir`. |
| `check` | A shell command run in `dir` before each scheduled run (not before a manual one). Exit 0 starts the run and its first 2,000 characters of stdout are appended to the first message as `check output`; a nonzero exit or a 30 s timeout skips the run without a session and is recorded as `skipped` with the reason in `plasma stem logs` and `/stem`. A scheduled start that fails otherwise (a missing `dir`, an unknown `model`) is recorded the same way, once per due time. It runs with your privileges like any shell command. |

The body is the stem's instructions. Next to the file the server keeps `<name>.memory.md`; its path is in the stem's system prompt, and the stem reads and appends to it with the normal file tools. A run that is overdue when the server starts (its last scheduled time passed with no run since) fires once, a stem that is still running is skipped, and edits to the files apply within seconds without a restart.

Scheduled and triggered stem runs respect `[agents] max_concurrent` too: while that many stem runs are in flight, a due stem waits and starts on a later 15 s tick, still counting as overdue. Its subagents count toward the cap as well. A run in flight when the server restarts resumes like any interrupted turn. `plasma stem pause`, `resume` and `m` keep the file's age, so a run that was overdue before them still fires; saving the file in an editor counts as a fresh start for the schedule.

A stem run is autonomous: it and every subagent under it run in yolo mode whatever the server's setting, so nothing waits for an answer, and they have no `question` tool. Deny rules still apply. The stem tools of a creation session never ask either.

A project can carry its own stems in `<project>/.plasma/stems/*.md`, in the same format; they load only for a project you trusted with `plasma trust` (an untrusted project's stems are ignored, so a repository cannot start a job or a `check` on its own) and are picked up within seconds. Their `dir` defaults to the project root, and their memory file lives in `~/.plasma/stems` beside your own. When a project stem has the name of one of yours, yours wins and the project's is listed as an error naming both files.

Create one with `/stem new` or `plasma stem new`: the session's agent interviews you, writes the file, test-runs it and confirms. Only that session has the four tools `stem_create`, `stem_update`, `stem_list` and `stem_run`; other sessions never see them, so they add nothing to a normal request.

`plasma stem list|new|run|logs|pause|resume|edit|rm` talk to the running server (starting it when needed). `/stem` opens the list beside the selected stem's schedule, triggers, model, directory, check, last run and instructions: enter opens the latest run (read-only: only the stem writes to it, and esc comes back), `n` germinates, `r` runs now, `p` pauses or resumes, `m` picks its model from the same list as `/models`, `d` deletes (`y` confirms), which also works on a stem whose file has an error; past runs stay in `/sessions`.

### Running stems without a terminal

The server runs stems only while it is up. `plasma service install` registers `plasma serve` so it restarts if it dies: on macOS a launchd LaunchDaemon (`/Library/LaunchDaemons/to.superaligned.plasma.plist`) that runs as you and starts at boot, without a login; on Linux a systemd user unit (`~/.config/systemd/user/plasma.service`) that starts at login. On macOS, install and uninstall run `sudo` to write the plist and load it. It records your `PATH` and `HOME` at install time (so `check` commands and stems find your tools; install again after changing `PATH`. On macOS, uninstall the previous service first if its settings changed, which stops the managed server), and logs to `~/.local/share/plasma/log/service.log`. Turns a restart interrupts run again when the server starts, followed by the prompts queued behind them. A prompt that reached the transcript but not the model before a restart is sent once, by a rerun that survives further restarts. If another plasma server holds the store, the service waits and takes over when that server exits. Run `plasma stop` to switch sooner, but it ends the sessions on the current server. With the service installed, `plasma stop` restarts the server with the new settings; `plasma service uninstall` removes it and stops the server it ran, and `plasma service status` shows both. `--dir <path>` only writes the plist and the unit there, for inspection. A laptop that is asleep runs nothing; a run that came due meanwhile fires once on wake.

## Cells

A cell is the plugin unit. Provider cells built into the binary: `anthropic`, `openai`, `openai-compatible` (`localhost:8000`), `gemini`, `openrouter`, `groq`, `deepseek`, `mistral`, `xai`, `ollama`, `lmstudio` and `chatgpt` (subscription). An installed cell replaces the built-in of the same name:

```toml
# ~/.config/plasma/cells/together/cell.toml
kind = "provider"
wire = "openai-chat"                    # or "openai-responses", "anthropic"
base_url = "https://api.together.xyz/v1"
auth = { env = "TOGETHER_API_KEY" }

[[models]]
id = "meta-llama/Llama-3.3-70B-Instruct-Turbo"
price = { input = 0.88, output = 0.88 } # USD per million tokens
max_output = 16384                      # optional: output token cap
context = 131072                        # optional: context window
efforts = ["none", "low", "high", "xhigh"]  # optional: the levels this model takes, any labels
default = "high"                        # optional: level used when none is chosen; must be in efforts
mandatory = false                       # optional: the model always reasons (no "none")
reasoning = false                       # optional: this model takes no effort at all
thinking = "budget"                     # optional, anthropic wire: "adaptive", "budget" or "both"
effort = "high"                         # legacy: the ladder low..max up to this level
wire = "openai-responses"               # optional: override the wire this model goes over (openai-chat or openai-responses)
```

An `openai-chat` cell with a base URL on the `https://api.openai.com` origin, such as `https://api.openai.com/v1`, uses the `"openai"` style automatically. Other origins use the `"default"` style. An explicit `style` overrides either choice. The built-in `openai` and `chatgpt` cells use the Responses wire; subscription requests through `chatgpt` omit the output cap.

| Wire | Request field for `max_output` |
| --- | --- |
| `openai-chat` with `style = "openai"` | `max_completion_tokens` (includes reasoning tokens) |
| `openai-chat` with `style = "default"`, `"openrouter"`, or `"deepseek"` | `max_tokens` |
| `openai-responses` | `max_output_tokens` |
| `anthropic` | `max_tokens` |

Set `discovery = "litellm"` to use LiteLLM discovery or `discovery = "none"` to disable discovery for the cell.

Reasoning levels. A level is an opaque label (`[a-z0-9_-]`, up to 32; `off` is `none`). A model's levels come from the first source that knows them:

1. `[[models]]` in the cell file (`efforts`, `default`, `reasoning = false`, legacy `effort`).
2. What the provider reports, fetched in the background and cached for 24 hours under `~/.local/share/plasma/discovery/<cell>.json`: OpenRouter (`reasoning.supported_efforts`), Anthropic (`/v1/models` capabilities), ChatGPT (`supported_reasoning_levels`), xAI (`/language-models` `capabilities`), DeepSeek (`effort`), Ollama (`/api/show` thinking values), LM Studio (reasoning capability), and LiteLLM gateways (`GET <base>/model/info`, then `/v1/model/info`, 5 s timeout, auto-detected on hosts that are not a known provider). Restarting the server (`plasma stop`, then `plasma`) drops the cache. Discovery never blocks a request.
3. A built-in table by model-name prefix (Claude, GPT-5/6, o-series, gpt-oss, Gemini 2.5/3, Grok 4.6/4.7, DeepSeek V4). An unknown model has no levels.

`plasma doctor` shows the source and the levels of the selected model. `/effort` lists the available levels. `/effort <label>` changes the current session’s effort and remembers that choice for new sessions. Existing sessions keep their own choice. A request spells the label per wire: `reasoning_effort` on chat cells, `reasoning.effort` on OpenRouter and the Responses wire, `thinking` plus `output_config.effort` on Anthropic (a token budget on the 4.5 models), and `thinking` enabled or disabled with `reasoning_effort` on DeepSeek. A label the model lacks is rejected when you pick it explicitly (`#<label>`) and clamped when it comes from `effort`.

Built-in limits cover current Anthropic models (128K output, adaptive thinking; 64K and a thinking budget for the 4.5 models) and OpenAI `gpt-5*` and `gpt-6*` on the Responses wire. An unknown Anthropic model gets `max_tokens` 32000 and no thinking; an unknown OpenAI model, and every OpenAI-compatible chat model the table and the provider do not know, gets neither an output cap nor reasoning effort. On a chat-wire gateway the built-in levels of `claude-*` and `gpt-*` models stop at `high` until the gateway reports its own. Reasoning shows in the transcript only when the provider returns it: the Responses wire asks for `summary = "auto"` summaries, the chat wire reads `reasoning_content` and `reasoning`, and the `reasoning` setting in `/settings` shows or hides it.

A gateway that serves both endpoints, such as varco, returns no reasoning for `gpt-*` models on `/chat/completions` but does return summaries on `/responses`. So on an `openai-chat` cell, models whose id is `gpt-*`, `o1*`, `o3*` or `o4*` (also behind a prefix such as `openai/`) go to `/responses` by default, with no config; `gpt-oss*` and every other model stay on chat. Cells with the `openrouter` or `deepseek` style are left alone. If `/responses` answers 404 or 405, or a 400 that says the endpoint is unsupported, the request is retried once on chat and the cell stays on chat until the server restarts; auth errors, 429 and 5xx are not retried. A `wire` in a `[[models]]` entry overrides the default either way: `wire = "openai-chat"` keeps a `gpt-*` model on chat, `wire = "openai-responses"` sends a model to `/responses` without the fallback. Summaries still depend on the model: a short question may return none.

A cell's key comes from its environment variable, else from `~/.local/share/plasma/credentials/<cell name>`. Keys are never logged. `plasma login chatgpt` or `/connect chatgpt` writes `credentials/chatgpt.toml` (mode 0600) and refreshes it on demand. `/connect <cell> <key>` writes `credentials/<cell>` (mode 0600); `/connect custom <name> <base-url> [key]` also writes `cells/<name>/cell.toml`. Anthropic is API-key only. `plasma doctor` shows which cells have a credential.

## Skills

Plasma reads skills the way Claude Code does, from both tools' folders, so one install serves both. A skill is a folder holding `SKILL.md` and any supporting files, exactly one level below a root. A symlinked folder is followed, and a real folder loads once however many links reach it. A folder named `synced` (any case) is skipped. Edits, additions and removals are picked up on the next use; nothing needs a restart. A scan reads only regular files of at most 1 MiB (a pipe, a device or a larger file is skipped with a warning) and stops, with a warning, after 20,000 folder entries, 4,000 files or 16 MiB. What you own is read first (personal skills, personal commands, plugins, then project skills and commands), so a repository cannot use those limits up before your own skills are read; past a limit the first names in sorted order stay. A folder of over 5,000 entries is skipped whole, with a warning.

| Source | Where |
|---|---|
| Personal skills | `~/.plasma/skills/<name>/`, then `~/.claude/skills/<name>/` |
| Project skills | `.plasma/skills/<name>/`, then `.claude/skills/<name>/`, in the session directory and every parent up to the repository root, nearest first; the home directory never counts as a project |
| Commands | `commands/<name>.md` under the same personal and project roots; a subfolder becomes a prefix (`commands/deploy/prod.md` is `/deploy:prod`). A command takes the same frontmatter as a skill except `name` |
| Plugins | `~/.plasma/plugins/<plugin>/` and the plugins Claude Code installed, found through `~/.claude/plugins/installed_plugins.json`, which is only read; a plugin that `enabledPlugins` in `~/.claude/settings.json` turns off is left out |

When two sources use one name, the earlier row wins, and within a row the earlier root, so a personal skill beats a project one and `~/.plasma` beats `~/.claude`. A same-named skill beats a command. The built-in `/review` and `/init` beat everything. A skipped duplicate is logged as a warning, as is an unreadable skill or an unreadable `installed_plugins.json`.

A plugin is named by `.claude-plugin/plugin.json`, else by its folder (or its `installed_plugins.json` key). Its parts are namespaced: `skills/<dir>/SKILL.md` is `/<plugin>:<dir>` (a frontmatter `name` replaces the last part and `name: <plugin>:x` is not prefixed twice), a root `SKILL.md` is `/<plugin>:<name>`, and `commands/**/*.md` is `/<plugin>:<command>`. Each part also answers to its bare name, `/<command>`, unless a skill or command, or an earlier plugin's part, already has that name. A personal or project skill folder that holds `commands/`, `agents/` or `skills/` is such a plugin named for the folder: `~/.plasma/skills/superflow` gives `/superflow`, `/superflow:brainstorm` and `/brainstorm`. A plugin's `agents/*.md` are agent types named `<plugin>:<agent>`, listed with the other agents.

A skill runs as `/name args` at the start of a message. The command is the frontmatter `name`, else the folder name, which also runs it; matching ignores case. A name with a control, zero-width, bidirectional or private-use character, `<`, `>` or a blank other than one space inside is skipped with a warning. Malformed frontmatter loads as no metadata. `---` must be the first line.

| Frontmatter | Effect |
|---|---|
| `name`, `description` | The command and its listing text; the description defaults to the first body line |
| `when_to_use` | Appended to the description in the model's listing |
| `argument-hint` | Shown in completion and `/skills` |
| `arguments` | Names for the positional arguments (a list or a space-separated string) |
| `disable-model-invocation` | `true` keeps the skill out of the model's listing and the `skill` tool |
| `user-invocable` | `false` hides it from `/` completion and `/name` does not run it; the model can still load it |
| `allowed-tools` | Pre-approves matching calls (`Bash(git add *)`, `Read`) for the turn that loads the skill, including those of the skills it `uses` |
| `model`, `effort` | The model (`<cell>/<model>`; any other value keeps the session's) and reasoning effort for the turn that loads the skill |
| `uses` | Plasma only: skills expanded before this one |

Booleans take `true`/`false`, `yes`/`no`, `on`/`off`, `1`/`0`. Other keys are ignored: `disallowed-tools`, `context`, `hooks`, `paths`, `shell`, `metadata`, `license`, `compatibility`.

The body is expanded once, from the file's own text, so an argument can never become a placeholder, a command or a mention:

- `$ARGUMENTS` is the whole argument text; `$ARGUMENTS[N]` and `$N` are the Nth word (from 0, shell-style quotes group words); a name from `arguments` is its word, empty when missing. A `$N` with no such word stays as written. `\$1` writes a literal `$1`.
- `${CLAUDE_SKILL_DIR}` (also `${PLASMA_SKILL_DIR}`), `${CLAUDE_SESSION_ID}`, `${CLAUDE_PROJECT_DIR}` (the session directory) and, in a plugin, `${CLAUDE_PLUGIN_ROOT}`.
- When no placeholder took the arguments, `ARGUMENTS: <text>` is appended.
- `@./file` inlines a file inside the skill's folder and `@other-skill` another skill.
- `` !`cmd` `` and a fenced block opened by ```` ```! ```` run in the session directory with stderr merged and a two-minute limit; the output replaces them. `!` must start a line or follow a blank. Each argument value is quoted for the quotes it sits in (bare, `'…'` or `"…"`), so it reaches the command as one literal word. Where that quoting cannot be followed, an argument takes only plain words (letters, digits and `_-.:/@%+=,~`) and any other value stops the skill: a command that ends inside a quote or has a `#`, `$'…'`, `$(…)`, backticks, a here-document or a `${…}` of its own, and one that hands text to another parser (`eval`, `sh -c`, `ssh`). A path (`${CLAUDE_SKILL_DIR}`, `${CLAUDE_PROJECT_DIR}`) is not an argument: it is quoted, spaces included, never refused. A command that fails stops the skill with `Shell command failed for pattern ...`, which names its exit status and never its output; exit 1 is accepted for `grep`, `find`, `diff` and `git diff`.

Inline commands follow your permission rules and never prompt. Each one goes through the same request hooks and start and finish events as a model's shell call, so a hook can deny, change or watch it. A deny rule stops the skill. Under `--yolo` everything else runs. Otherwise a command runs only when a rule allows it or the skill's `allowed-tools` does, and anything else stops the skill. The same applies to project skills. If the server restarts while a skill is still expanding, its commands may already have run: the load ends as failed (`skill.failed`, reason `restart`) instead of running them again, the model does not see the raw `/name args`, and the input is marked rejected (reason `restart`) so the command can be sent again.

```toml
[skills]
enabled = true    # off: no skill commands, nothing loaded
model = true      # on: the model may load skills itself with the `skill` tool
```

Change both settings in `/settings`; they apply at once. With `model` on, the `skill` tool lists every skill the model may load, one `- name: description` line each (description plus `when_to_use`, at most 1,536 characters). The listing spends about 1% of the session model's context window, four characters per token. Names count against that budget: when they do not all fit, the listing ends with `…and N more`; when only descriptions do not fit, they drop from the last skill backward. A skill named but not listed can still be loaded by name. The built-in `/review` and `/init` are not listed, and neither is `cascade`, which only a turn whose prompt says `cascade` may load (it is offered then even with `model` off). With no skill to list, the tool is absent and the request prefix is unchanged. See [the transcript display](tui-interfaces.md#skill-invocations).

A skill folder nested below the session directory (a monorepo package's own `.claude/skills`) is not read.

## Agents and workflows

Agent definitions are markdown with frontmatter (`name`, `description`, `tools`, `model`) in `agents/` of every `.plasma` layer. The `agents/*.md` of a [plugin](#skills) are agent types too, named `<plugin>:<agent>`, with Claude Code tool names (`Bash`, `WebFetch`) read as Plasma's and `disallowedTools` taken away from `tools` (or from every tool when `tools` is absent). An entry with a scope, `Bash(rm *)`, takes the whole tool away, and `mcp__server` (or `mcp__server__*`) every tool of that MCP server. A running agent whose type is no longer defined stops with an error instead of running with every tool; when a plugin list (`installed_plugins.json`) could not be read just now, the error is one to retry, so a resumed agent is not lost for good. Only you run one, by mentioning `@name` in a prompt or naming it in a workflow script; subagents the model starts are plain copies of the session. Workflow scripts are `.js` files in `workflows/` of every `.plasma` layer. See [workflows](workflows.md).

## `[tui]`

The client reads the `[tui]` table of `~/.plasma/config.toml` at startup and never writes it (`crates/plasma-tui/src/config.rs`). `PLASMA_CLI_CONFIG_CONTENT`, when set, replaces the file's text. The server ignores `[tui]`, and a project's `.plasma/config.toml` does not change the client.

```toml
[tui.terminal]
screen = "inline"
title = true

[tui.session]
thinking = "hide"

[tui.keybinds]
"session.list" = "ctrl+y"
"workflow.stop" = "none"
```

If the file or the table is missing, the client uses defaults. If it cannot be read or decoded, the client prints `plasma-tui: <path>: <error>; using defaults`, logs the same line, and starts with defaults.

### Keys the Rust client honours

| Key under `[tui]` | Effect in the Rust client |
|---|---|
| `keybinds.<id>` | Rebinds the 15 ids listed in the [cheatsheet](cheatsheet.md#rebindable-keys). `"none"` or `false` unbinds. |
| `keybinds.leader` | The first key of a `<leader>` sequence. Only `session.toggle.thinking` accepts a sequence. |
| `theme.name` | Accepted and mapped to the one Console palette. Any name, including old ids such as `darkened`, `catppuccin-mocha` or `plasma-dark`, gives the same result. See [themes](themes.md). |
| `session.thinking` | `show` (default) or `hide`: reasoning visibility the first time a session is shown. `ctrl+x t` overrides it per session. |
| `terminal.title` | `true` sets the terminal title (`plasma` and `plasma · input needed`); terminal multiplexers such as tmux use it to rename panes and windows. Default `false`. |
| `terminal.screen` | `inline` draws an inline viewport under the terminal's scrollback. Default `fullscreen`: the alternate screen, with a transcript that `pageup`, `pagedown` and the mouse wheel scroll, printed back to the main screen on quit. `plasma --inline` and `--fullscreen` override it for one launch, and `/mode [inline|fullscreen]` switches while running. |
| `terminal.kitty_keyboard` | `false` never requests the Kitty keyboard protocol. Default `true`: the client requests it only when the startup probe says the terminal supports it. |
| `workflow.large_run.agents` | The projected agent count at which a workflow launch shows the large-run warning. Default `25`. |
| `workflow.large_run.tokens` | The projected token count at which a workflow launch shows the large-run warning. Default `1500000`. |

The client parses `session.grouping`, `session.verbosity`, `session.markdown`, `terminal.copy` and a top-level `model`, but v1 does not act on them. All other keys from earlier clients, for example `tabs.*`, `diff.*`, `animations`, `mouse` and `leader.timeout`, are ignored.

### Retired keybind ids

`crates/plasma-tui/keybind-manifest.json` lists every keybind id earlier clients defined. Ids marked `reserved: true` are tombstones with no command. The client parses every id and binds only its 15; an unknown or retired id is ignored, never an error. The [cheatsheet](cheatsheet.md#ids-this-client-does-not-bind) lists both groups.

## `state.toml`

The Rust client keeps its own state in `state.toml` (`crates/plasma-tui/src/state.rs`). It never writes to `config.toml`.

- **Location.** `$XDG_STATE_HOME/plasma/state.toml`, else `$HOME/.local/state/plasma/state.toml`.
- **Permissions.** Each write creates a new temporary file with mode 0600, sets 0600 again, then renames it over `state.toml`. The write never follows a symlink at the temporary path.
- **Contents.** A versioned envelope (`version = 1`) with:
  - `approvals`: workflow launch consent, as project directory → workflow name → script digest. An `always` answer in the launch dialog adds an entry. If the script changes, its digest changes, and the client asks again. `/approvals` lists the entries for the current project, and `x` revokes one. See [workflows](workflows.md#launch-approval).
  - `preferences`: `model` and `recent_models` are unused since the shared model selection moved to the server; they stay in the file and are neither read nor written. A session created without a model starts on the shared selection — the last model picked outside a session, or `model` in `config.toml` — and picking a model inside an active session changes only that session. With neither, the footer shows `no model` and a prompt opens the picker. And `settings`, which `/settings` and `/theme` write:
    - `screen`: `fullscreen` or `inline`. It wins over `terminal.screen` in `[tui]`; a `--screen` flag wins over it.
    - `thinking`: whether reasoning shows in a newly opened session. It wins over `session.thinking`.
    - `theme`: `auto`, `truecolor`, `256`, `16` or `mono`, the colour tier. `auto` keeps the detection in [themes](themes.md#colour-tier).
- **`/settings` view.** Below the three editable rows it lists the active session's state (model, effort, fast, goal, agent, whether reasoning shows here, directory, branch) and the server's (connection, configured model), then the keys. Those rows are read-only; `/fast`, `/effort` and `/models` change them.
- **Failure.** If the file is missing or unreadable, the client starts with no saved approvals and asks again.

## Logs

The detached server writes stdout and stderr to `$XDG_DATA_HOME/plasma/log/server.log`, else `$HOME/.local/share/plasma/log/server.log`. The launcher sets mode 0600 on the file, including before rotation to `server.log.1` at 5 MiB. Restart the server to apply this to an existing active log.

The client log is `$XDG_DATA_HOME/plasma/log/tui.log`, else `$HOME/.local/share/plasma/log/tui.log` (`crates/plasma-tui/src/logging.rs`).

- The file has mode 0600 and its directory has mode 0700.
- The client redacts every line before it writes it, so a password in a handshake error or an `Authorization` header does not reach the file.
- At 2 MiB the file rotates once, to `tui.log.1`.
- Transcript bodies are not logged unless `PLASMA_LOG_TRANSCRIPT=1` (or `true`). Those lines are redacted too.
- On an open event subscription, the client logs each loss reason at most once: `malformed_frame`, `oversized_frame`, or `invalid_known_payload`. These lines contain no event data.
- After a panic, the client restores the terminal, then prints `plasma-tui crashed. Diagnostics: <path>`.

### Composer drafts

On Unix, reopening a session restores its unsent composer draft locally. It
never submits it. Drafts for sessions live in `plasma/drafts/` under
`$XDG_STATE_HOME` (or `~/.local/state`), in an owner-only directory (`0700`)
with owner-only files (`0600`). A fresh prompt without a session isn't stored,
and inline `/connect` and `/login` credentials aren't saved.

Saving is best-effort and never holds back a prompt. A failure shows one notice
per run and sending continues.

- A changed draft is written at most once a second, and when the client exits
  or switches session. A killed client can lose the last second of typing.
  Moving the cursor alone writes nothing.
- The store keeps up to 64 session files and removes the least recently
  written ones to make room.
- A session file holds at most 1 MiB and eight unresolved submissions. Past
  either limit the oldest submissions are dropped, then the draft.
- Unreadable, malformed, or unsupported-version draft files are preserved.
  Close the client before moving a file aside for manual recovery.
- Only one client holds the store at a time. Other clients start normally and
  keep their drafts in memory.

The client checks uncertain submissions by request ID. Only a successful
lookup with no receipt can trigger a resend under the same ID. After a client
restart, that result makes the submission recoverable instead of sending it.
If the session is missing or the lookup fails, the submission stays saved
without being sent or restored. Use `/recover-draft` from an empty composer
to put a rejected or never-received submission back in the editor. Retrying
a rejected prompt removes its saved copy.
