# CLI development guide

- The CLI does not render a TUI. The default command finds or starts the server, then spawns the Rust client (`plasma-tui`) through `src/tui-process.ts`: it resolves the binary (`PLASMA_TUI_BIN`, the installed sidecar, then the workspace build with `PLASMA_TUI_DEV=1`), probes `--version`, writes one JSON handshake on stdin, and relaunches on exit code 75. Keep `TUI_CLIENT_VERSION` and `TUI_HANDSHAKE_VERSION` in step with `crates/plasma-tui/src/wiring.rs`.
- The CLI owns `cli.json`: schema, keybind definitions, migration and persistence live in `src/config/` (`schema.ts`, `keybind.ts`, `migrate.ts`, `persist.ts`). The Rust client reads the file and never writes it. Self-reload state lives in `src/reload-state.ts` and `src/self-reload.ts`.
- After changing keybind definitions, regenerate the committed manifest with `bun run generate:keybind-manifest` (`--check` verifies it). Never delete a keybind id that a released `cli.json` may contain; mark it `reserved: true` instead, so old files still parse.
- Reach the server from CLI code through `@plasma/client`; do not add dependencies on legacy sync state.
- Preserve established CLI behaviour unless the task intentionally changes it.
- Rendering, keys and client state belong in `crates/plasma-tui*`, not here. See the root `AGENTS.md`.
