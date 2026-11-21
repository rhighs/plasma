# tui-drive

Drive the real `plasma` and `plasma-tui` the way a person does, one command at a time: type, press keys, read the screen, wait for a state. Each session is a fully isolated Plasma (temporary HOME and XDG dirs, its own `plasma serve`, a loopback replay provider standing in for the model, the TUI in a tmux pane on a private socket). Stdlib-only Python.

Prerequisites: `tmux`, Python 3.11+, and debug binaries from this worktree, `cargo build -p plasma-cli -p plasma-tui`. They are read from `target/debug`; override with `start --bin-dir DIR` or `PLASMA_BIN_DIR`. Sessions live under `$DRIVE_DIR` (default `$TMPDIR/plasma-tui-drive`). Verified on macOS; `stop` finds a session's processes with `ps -E` there and `ps e` elsewhere.

```sh
d="script/tui-drive/drive.py -S a1"
script/tui-drive/drive.py start --name a1 && $d submit "::write notes.txt hi" && $d wait-for "allow once" && $d keys 1 && $d wait-idle
$d submit "::spawn 3" && $d wait-idle && $d screen
$d server restart && $d wait-for "· reconnecting" --gone && $d provider-log
$d events --type turn --tail 4
$d stop
```

Pass `-S ID` to every command (or `export DRIVE_SESSION=ID`; the Bash tool of an agent does not keep exports between calls). With exactly one session, `-S` may be left out; `stop` always needs it. Several sessions can run in parallel. Every screen-printing command ends the same way: a header line (size, `alt` for the fullscreen alternate screen or `inline`, cursor, `PANE-EXITED(status)` when the TUI died), then the rows with blank runs collapsed (`--full` keeps them, `-n` numbers them). `-q` suppresses the screen.

## Commands

| Command | Does |
|---|---|
| `start [--name ID] [--size WxH] [--inline] [--yolo] [--first-run] [--model replay/alpha] [--bin-dir DIR] [--env K=V] [--config TOML] [--file PATH=CONTENT] [--git] [--scenario FILE.py] [--plasma-args ...]` | New session, launches `plasma`, prints the first paint time and screen. `--first-run` has no model and no replay cell. `--file` and `--git` seed the work dir (`<session dir>/work`). |
| `keys TOKEN... [--text]` | Tokens that are tmux key names are keys (`Enter Escape Tab BTab Space BSpace Up Down Left Right Home End PageUp PageDown F1`, `C-c`, `M-x`, `ctrl+t`, `alt+Enter`, `hex:1b5b41`); everything else is literal text, always with `--text`. Returns once the screen is quiet for 150 ms. |
| `type TEXT`, `submit TEXT`, `paste TEXT\|--file F` | Literal text, text and Enter, bracketed paste (`\n` is a newline). |
| `screen [--scrollback] [--ansi] [-n] [--full]` | The pane. `--scrollback` includes history (inline mode prints there), `--ansi` shows colours and reverse video. |
| `wait-for REGEX [--timeout S] [--gone] [--history] [-i] [--show]` | Poll the screen; exit 2 and dump it on timeout. |
| `wait-idle [--timeout S]` | The server reports no active turn. |
| `resize WxH`, `mouse click\|drag\|wheel-up\|wheel-down COL ROW [--to-col C --to-row R] [-N n]` | SIGWINCH, SGR mouse events (0-based, fullscreen only). |
| `provider-log [--tail N] [--all]` | Every model request the TUI caused (message count, tools, size, directive, outcome; `client_closed` means the TUI aborted the stream) and any blocked egress. |
| `provider release [gate] [--sticky]`, `hold [gate]`, `fail-next STATUS[:N] [--retry-after S]`, `models a,b [--delay-ms N]`, `body N`, `state`, `reload` | Live control of the replay provider and the request bodies it saw. |
| `server stop\|start\|restart\|kill` | The session's own server only (`plasma stop`, `plasma serve`, SIGKILL). |
| `tui kill [--signal KILL]`, `tui close-terminal`, `tui relaunch [--continue] [--resume ID] [--inline\|--no-inline]` | Kill the TUI process, SIGHUP the pane like closing the window, start it again. |
| `plasma ARGS...`, `api PATH [--method M --body JSON]`, `events [--type RE] [--tail N]`, `logs tui\|server` | The CLI in the isolated env (`plasma doctor`, `plasma sessions`), the session server's HTTP API, durable events from `kernel.db`, logs. |
| `list`, `stop [--keep] [--all]` | Sessions; kill everything the session started and delete it (`--keep` leaves logs, db and `provider/provider.jsonl`, `provider/bodies/` for a post-mortem). |

## Replay provider

Provider `replay` serves models `alpha`, `bravo` and `reasoner` (streams reasoning). A `::directive` on the first line of the prompt picks the behaviour; any other prompt is answered with `ok#N [model] <prompt>`.

| Prompt | The model |
|---|---|
| `::say TEXT` | replies TEXT |
| `::slow [words] [ms]`, `::long [N]`, `::big KB`, `::unicode` | streams slowly (default 60 words, 80 ms); N blocks of markdown ending `END-OF-LONG`; one huge answer; wide, combining, RTL and emoji text |
| `::hold [gate]` | streams a partial answer, then blocks until `provider release [gate]` |
| `::shell CMD`, `::bg CMD` | calls `shell` (foreground or background), then summarises |
| `::write PATH TEXT`, `::read PATH`, `::edit PATH OLD NEW`, `::reads N`, `::tool NAME {json}` | calls the file or named tool |
| `::ask [json questions]` | calls `question` (a choice and a free-text question by default) |
| `::spawn N [--bg] [--child "::child {i} delay=3"]` | N parallel `agent` calls; each child runs `::child i [delay=S]` or the given directive |
| `::err 429\|500\|503\|529\|401\|400 [retry_after] [times=N]`, `::err stream` | HTTP error (or an error frame mid-stream) N times, then succeeds |
| `::stall [s]`, `::silent [s]`, `::cut`, `::badjson`, `::empty`, `::length`, `::usage N`, `::reason TEXT` | stalled, cut or malformed streams, a huge usage report, reasoning |
| `::plan [[{"op":"text","text":"a"}],[{"op":"tool","name":"shell","args":{"command":"ls"}}]]` | one list of ops per model step (`text`, `tool`, `sleep`, `hold`, `error`) |

For anything else, `start --scenario my.py` loads a file defining `plan(req)`, which returns a list of ops or `None` to fall back to the directives. `ops` is injected (`ops.text("..")`, `ops.tool("shell", {...})`, `ops.hold()`, `ops.http_error(429, "slow", retry_after=2)`, `ops.stall(s)`, `ops.cut()`); `req` has `last_user`, `k` (model steps since the user message), `tool_results`, `model`, `is_child`. `provider reload` re-reads it.

## Isolation

- The environment of every process is built from scratch: `HOME`, `XDG_*` and `TMPDIR` are inside the session dir, no API keys or `PLASMA_*` variables are inherited, and `--env` cannot set `HOME` or `XDG_*`.
- It refuses to run when the sessions dir is, contains or lies inside your real home or your real plasma config, data and state dirs. Session ids are `[A-Za-z0-9_-]`.
- tmux uses its own `-L plasma-drive-ID` socket and no config file. `server kill` signals only the pid in the session's own `server.toml`, and only when its `exe` is the chosen `plasma`.
- No external calls: the only model cell is the loopback replay provider, and `[web.search] provider = "none"` is written to the config. `HTTP(S)_PROXY` points at the replay server, which refuses and logs everything else (`provider-log` prints `EGRESS ATTEMPTS`). `web_fetch` and `web_search` ignore proxies, so do not script `::tool web_fetch` at a real host.
- `stop` closes tmux, then terminates (SIGTERM, SIGKILL after 8 s) every process that carries the session's marker in its environment (`PLASMA_DRIVE_DIR`): server, TUI, provider and any background shell a prompt started. It removes the tmux socket and the dir, and exits 1 if a process survived.

## Tips

- After `submit`, run `wait-idle` (or `wait-for` on the final text) before asserting; `keys` and `submit` return on a quiet screen, so a streaming answer is only a snapshot.
- While the server is down the TUI reconnects with a backoff of a few seconds and delivers a prompt typed meanwhile afterwards, so `wait-idle` can pass before the turn exists; `wait-for "· reconnecting" --gone` (the status bar; the transcript keeps its own `connection lost` line) first.
- With a TUI open, its `plasma` launcher revives a stopped or killed server within about 2 s (`server restart` waits up to 3 s for it). To keep it down, `tui close-terminal` first.
- `--config` TOML is appended to the session's `config.toml`; do not redeclare `[web.search]`.
