# tui-drive

Drive the foreground `plasma` binary in a private tmux pane, with temporary HOME and XDG directories and a loopback replay provider instead of a live model. The driver uses only the Python standard library.

Prerequisites: tmux, Python 3.11+, and `cargo build -p plasma-cli --bin plasma`. The driver reads `target/debug/plasma` by default; use `start --bin-dir DIR` or `PLASMA_BIN_DIR` to override. Test sessions live under `$DRIVE_DIR` (default: `$TMPDIR/plasma-drive`).

```sh
export DRIVE_SESSION=a1
script/tui-drive/drive.py start --name "$DRIVE_SESSION"
script/tui-drive/drive.py submit "::say reopen-this-session"
script/tui-drive/drive.py wait-for "^ *reopen-this-session *$"
script/tui-drive/drive.py tui close-terminal
script/tui-drive/drive.py tui relaunch --continue
script/tui-drive/drive.py wait-for "^ *reopen-this-session *$"
script/tui-drive/drive.py stop
```

Pass `-S ID` to every command (or `export DRIVE_SESSION=ID`; the Bash tool of an agent does not keep exports between calls). With exactly one session, `-S` may be left out; `stop` always needs it. Several sessions can run in parallel. Every screen-printing command ends the same way: a header line (size, `alt` for the fullscreen alternate screen or `inline`, cursor, `PANE-EXITED(status)` when the TUI died), then the rows with blank runs collapsed (`--full` keeps them, `-n` numbers them). `-q` suppresses the screen.

## Commands

| Command | Does |
|---|---|
| `start [--name ID] [--size WxH] [--inline] [--first-run] [--model replay/alpha] [--bin-dir DIR] [--env K=V] [--config TOML] [--file PATH=CONTENT] [--git] [--scenario FILE.py] [--plasma-args ...]` | New session, launches `plasma`, prints the first paint time and screen. `--first-run` has no model and no replay provider. `--file` and `--git` seed the work dir (`<session dir>/work`). |
| `keys TOKEN... [--text]` | Tokens that are tmux key names are keys (`Enter Escape Tab BTab Space BSpace Up Down Left Right Home End PageUp PageDown F1`, `C-c`, `M-x`, `ctrl+t`, `alt+Enter`, `hex:1b5b41`); everything else is literal text, always with `--text`. Returns once the screen is quiet for 150 ms. |
| `type TEXT`, `submit TEXT`, `paste TEXT\|--file F` | Literal text, text and Enter, bracketed paste (`\n` is a newline). |
| `screen [--scrollback] [--ansi] [-n] [--full]` | The pane. `--scrollback` includes history (inline mode prints there), `--ansi` shows colours and reverse video. |
| `wait-for REGEX [--timeout S] [--gone] [--history] [-i] [--show]` | Poll the screen; exit 2 and dump it on timeout. |
| `resize WxH`, `mouse click\|drag\|wheel-up\|wheel-down COL ROW [--to-col C --to-row R] [-N n]` | SIGWINCH; raw SGR mouse sequences (0-based), for negative/wheel tests such as `inline-history-wheel-test.sh` since `plasma-tui` leaves mouse ownership with the terminal. |
| `provider-log [--tail N] [--all]` | Every model request the TUI caused (message count, tools, size, directive, outcome; `client_closed` means the TUI aborted the stream) and any blocked egress. |
| `provider release [gate] [--sticky]`, `hold [gate]`, `fail-next STATUS[:N] [--retry-after S]`, `models a,b [--delay-ms N]`, `body N`, `state`, `reload` | Live control of the replay provider and the request bodies it saw. |
| `tui kill [--signal KILL]`, `tui close-terminal`, `tui relaunch [--continue] [--resume ID] [--inline\|--no-inline]` | Kill the TUI process, SIGHUP the pane like closing the window, start it again. |
| `plasma ARGS...`, `events [--type RE] [--tail N]`, `logs` | Run the CLI in the isolated environment, inspect durable events in `store/sessions/*.jsonl`, or read `tui.log`. Close the pane process before running a second command that needs the store lock. |
| `list`, `stop [--keep] [--all]` | Sessions; kill everything the session started and delete it (`--keep` leaves logs, `store/sessions/*.jsonl` and `provider/provider.jsonl`, `provider/bodies/` for a post-mortem). |

## End-to-end suite

`e2e.py` runs the shared opaque-box TUI suite against the built binary. Build once, list the 78 cases, then run all cases or a focused tier/filter:

```sh
cargo build -p plasma-cli --bin plasma
script/tui-drive/e2e.py --list
script/tui-drive/e2e.py
script/tui-drive/e2e.py --tier 4 -k inline
```

Use `--bin-dir DIR` when the binary is outside `target/debug`, `-j N` for parallel isolated sessions, and `--keep-on-fail` to retain logs. Each case uses a private session directory and loopback replay provider; tmux is required. The suite is not part of CI: CI runs unit/workspace tests, while these terminal scenarios require tmux and add substantial runtime. Run it when changing TUI rendering, input, or terminal behavior; use the focused selection while iterating and the full suite before a broad TUI change.

The shell scripts in this directory remain separate because they assert terminal details not represented by the shared harness: terminal-native shell history and redraw preservation (`inline-redraw-test.sh`), mouse-mode and wheel behavior plus native history stability (`inline-history-wheel-test.sh`), and PTY resize behavior across modes including streaming and survey reflow (`pty-resize-test.sh`). The shared suite already covers related inline scrolling, resize ladders, and mouse ownership, but those checks do not subsume these script-specific assertions. Run the scripts for their respective behavior changes; ShellCheck checks their syntax, not their scenarios.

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

### Docker delegation from a host session

With the debug binary built and a sandbox image already present on a local Docker daemon, run:

```sh
script/sandbox-smoke --host-agent --image plasma-sandbox:alpine-3.23 --bin-dir "${CARGO_TARGET_DIR:-target}/debug"
```

This drives a regular TUI against one loopback provider. It pauses each child after a relative write, inspects the dedicated container, then checks removal after completion and after Escape. The test tags the local image temporarily and selects it through the disposable host config. Omit `--host-agent` to test `plasma sandbox` instead.

## Isolation

- The environment of every process is built from scratch: `HOME`, `XDG_*` and `TMPDIR` are inside the session dir, no API keys or `PLASMA_*` variables are inherited, and `--env` cannot set `HOME` or `XDG_*`.
- It refuses to run when the sessions dir is, contains or lies inside your real home or your real plasma config, data and state dirs. Session ids are `[A-Za-z0-9_-]`.
- tmux uses its own `-L plasma-drive-ID` socket and no config file. `tui kill` and `tui close-terminal` signal only the marked process in that test pane.
- No external calls: the only configured model provider is the loopback replay provider, and `[web.search] provider = "none"` is written to the config. `HTTP(S)_PROXY` points at the replay server, which refuses and logs everything else (`provider-log` prints `EGRESS ATTEMPTS`). `web_fetch` and `web_search` ignore proxies, so do not script `::tool web_fetch` at a real host.
- `stop` closes tmux, then terminates (SIGTERM, SIGKILL after 8 s) every process that carries the session's marker in its environment (`PLASMA_DRIVE_DIR`): Plasma, replay provider and any background shell a prompt started. It removes the tmux socket and the dir, and exits 1 if a process survived.

## Tips

- After `submit`, use `wait-for` on the final text before asserting; `keys` and `submit` return on a quiet screen, so a streaming answer is only a snapshot.
- `--config` TOML is appended to the session's `config.toml`; do not redeclare `[web.search]`.
