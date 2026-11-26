# Troubleshooting

## Model and configuration

If a prompt fails with "no model selected" or "unknown provider", use `/connect` to configure a provider and `/models` to choose a model. Set `model = "<provider>/<model>"` in `~/.plasma/config.toml` or set `PLASMA_MODEL` for a default. `plasma doctor` lists the providers and whether they have credentials. After editing settings or environment variables, exit Plasma and open it again.

If the data directory is locked, close the other Plasma process using it before starting a new one. Use separate temporary `HOME` and XDG directories for testing. Saved sessions in your regular data directory stay available when you reopen Plasma.

BFM is an external MCP integration, not a Plasma command. Use the BFM CLI for its status and `plasma mcp test bfm` to test the configured connection.

## Terminal input and clipboard

- With `TERM=dumb`, use a terminal that supports cursor addressing and set `TERM` to match it.
- `esc` closes an open overlay first. Press it again to interrupt a running turn. `ctrl+c` clears the prompt.
- If `shift+enter` submits the prompt, your terminal is sending a bare Enter. Use `ctrl+j` or `alt+enter`. In tmux 3.2+, enable `extended-keys` with `set -s extended-keys on`.
- Terminals don't acknowledge OSC 52 clipboard writes. Under tmux, Plasma can confirm copies when the outer terminal has the `clipboard` feature. Add it with `set -as terminal-features '<TERM>:clipboard'`.

## Logs

Find the terminal log at `$XDG_DATA_HOME/plasma/log/tui.log`, or `~/.local/share/plasma/log/tui.log` if the variable is unset. Transcript bodies are omitted unless you set `PLASMA_LOG_TRANSCRIPT=1`.

## macOS permissions

macOS may prompt again after each reinstall if the binary has an ad hoc signature. `install.sh` uses `PLASMA_CODESIGN_IDENTITY` if set, otherwise the first identity from `security find-identity -v -p codesigning`, then ad hoc signing if none is available. Run `script/codesign-setup` once to create a stable local signing identity, then reinstall.
