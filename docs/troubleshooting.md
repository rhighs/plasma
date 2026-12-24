# Troubleshooting

## Models and configuration

- **"no model selected" or "unknown provider"**: Run `/connect` in the TUI (or `plasma login <provider>`) to add credentials, then pick a model with `/models`. To set a default across sessions, add `model = "<provider>/<model>"` to `~/.plasma/config.toml` or export `PLASMA_MODEL`. Run `plasma doctor` to verify which providers have active keys. Restart `plasma` after changing config files or environment variables.
- **Locked data directory**: Close the other `plasma` process holding the lock before launching a new one, or isolate test runs with temporary `HOME` and XDG directories. Saved conversations stay intact when you reopen Plasma.

## Terminal input and clipboard

- **`TERM=dumb`**: Interactive mode requires cursor addressing. Switch to a capable terminal and set `TERM` accordingly.
- **Interrupting and clearing input**: `esc` closes popups and overlays first; press it again to interrupt a running turn. `ctrl+c` clears the current draft without stopping the turn or exiting.
- **`shift+enter` submits instead of inserting a newline**: Your terminal sends the same byte as bare `enter`. Use `ctrl+j` or `alt+enter` instead. Inside tmux 3.2+, enable extended keys with `set -s extended-keys on`.
- **Copying text**: In fullscreen, drag across transcript or draft text. Plasma sends it to the terminal through OSC 52 and shows `copied`, which does not confirm that the terminal accepted it. If pasting gives nothing, allow clipboard access in your terminal and, inside tmux, run `set -s set-clipboard on`. Otherwise hold `Shift` or `Option` while dragging and use your terminal's copy command. In inline mode, always select and copy with the terminal.

## Diagnostic logs

Client logs live at `$XDG_DATA_HOME/plasma/log/tui.log` (default `~/.local/share/plasma/log/tui.log`), with secrets redacted. Transcript text is never logged. When a provider rejects a request, the session shows the error type and `tui.log` also records the provider's own message, redacted and capped at 500 characters.

## macOS permissions

macOS can re-prompt for directory access after every reinstall if `plasma` only has an ad hoc signature. `install.sh` signs with `PLASMA_CODESIGN_IDENTITY` when set, otherwise looks up the `Plasma Local Signing` certificate from `security find-identity -v -p codesigning`, and falls back to ad hoc signing (`-`) if it is not installed.
