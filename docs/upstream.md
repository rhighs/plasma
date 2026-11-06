# Upstream

This repository is a downstream of OpenCode v2.

| | |
|---|---|
| Upstream repository | https://github.com/anomalyco/opencode (branch `v2`) |
| Git remote | `upstream` |
| Base commit | `c0d49f101c3079f4fb3f08af4026fb5cb0873745` (2026-09-27, `v2.0.18` + 22 commits) |

`upstream/dev` is **not** a superset of `v2` (it lacks thousands of v2 commits). Track `v2`.

## Removed surfaces

These were deleted on purpose. Upstream changes that only touch them can be ignored.

| Surface | Paths (upstream) |
|---|---|
| Desktop app (Electron) | `packages/desktop` |
| Web app and shared web UI | `packages/app`, `packages/ui`, `packages/session-ui`, `packages/web` |
| Hosted products | `packages/console/*`, `packages/enterprise`, `packages/stats/*`, `packages/function`, `packages/identity`, `services/*`, `infra/`, `sst.config.ts` |
| Marketing and docs site | `packages/posts`, `services/www`, `packages/storybook`, `artifacts/` |
| Embedding SDK and Cloudflare workerd runtime | `packages/sdk`, `*.workerd.ts` variants, `packages/server/src/workerd.ts` |
| Desktop browser plugin | `packages/plugin-browser` |
| Editor integrations | `sdks/vscode`, `github/` (GitHub Action), ACP command |
| Localization | `README.*.md`, `.opencode/glossary` |
| Distribution | npm/AUR/Homebrew publish scripts, Nix (`flake.nix`, `nix/`), curl installer, Docker, Node build target, auto-updater |
| Repository automation | most of `.github/workflows`, issue/PR bots, `.husky`, editor settings, `.opencode` maintenance agents |
| Terminal UI | `packages/tui`, `packages/theme`, `packages/merman`, `packages/latex`, the OpenTUI and Solid surfaces in retained packages (`packages/plugin/src/tui/`, `packages/simulation/src/frontend/` and `recording.ts` with their tests, `packages/client/src/solid/` and `test/solid-*`, `packages/cli/dev/`, `packages/cli/src/ui/timeline.tsx`, `packages/cli/test/vite-*`), `script/upgrade-opentui.ts`, `patches/solid-js@*` and the OpenTUI dependency. Replaced by the Rust client in `crates/` (see below). |
| Anomaly services | Console provider (`opencode.ai/console`), `models.opencode.ai` catalog fetch (opt-in only), MCP OAuth client metadata hosted on `opencode.ai`, update checks |

## The terminal UI is not tracked

The TypeScript/OpenTUI TUI (`packages/tui`) was replaced by a Rust client in `crates/plasma-tui`, `crates/plasma-tui-core` and `crates/plasma-protocol`. Upstream TUI changes are not ported:

- Ignore commits that touch only the terminal UI paths in the table above. When a commit also touches retained paths, take only the retained paths.
- `script/rename.ts` removes every terminal UI path in the table from the renamed worktree (`git rm`; the `dropped` list), so merging the renamed worktree never recreates them. Only a raw upstream diff that has not been renamed still contains them. Exclude them when you apply one, for example `git diff X^ X -- . ':!packages/tui' ':!packages/theme' ':!packages/merman' ':!packages/latex' ':!packages/plugin/src/tui' ':!packages/simulation/src/frontend' ':!packages/simulation/src/recording.ts' ':!packages/simulation/test/actions.test.ts' ':!packages/simulation/test/frontend-server.test.ts' ':!packages/simulation/test/recording.test.ts' ':!packages/client/src/solid' ':(exclude,glob)packages/client/test/solid-*' ':!packages/cli/dev' ':!packages/cli/src/ui/timeline.tsx' ':(exclude,glob)packages/cli/test/vite-*' ':!script/upgrade-opentui.ts' ':(exclude,glob)patches/solid-js@*'`.
- An upstream TUI feature is a reference for behaviour only. Port it to the Rust crates by hand, against `packages/protocol/openapi.json`.
- An upstream change to `packages/client` still matters for the CLI and for the desktop GUI in `superaligned-to/plasma-gui`. An upstream change to the server contract matters for the Rust client: run `bun run --cwd packages/protocol generate`, then `cargo test -p plasma-protocol --test contract`.

## Intentional divergences

- The project is renamed from `opencode` to `plasma`: the binary, the `@plasma/*` workspace packages, project config (`plasma.json`, `.plasma/`), global data/config under `plasma` XDG directories, `PLASMA_*` environment variables, database and log file names, built-in plugin and keybind IDs (`plasma.*`), the default theme and the wordmarks. An installed upstream `opencode` never shares config or a database with it. Names that outside services or packages define keep their upstream spelling: the models.dev provider IDs `opencode` / `opencode-go` and `OPENCODE_API_KEY`, the OpenCode Zen gateway headers, the Codex `originator`, the xAI, Cerebras, Tavily and GitLab OAuth identifiers, the MCP `ai.opencode/` metadata key, the `@opencode-ai/pty` binary and its `OPENCODE_PTY_RUNTIME_DIR`, and upstream's legacy files that are only read (`opencode-next.db`, `.git/opencode`, `/.well-known/opencode`). `script/rename.ts` holds the full list.
- Install from the repository (`./install.sh`); no release channels. Builds use channel `stable` and version `<pkg>+<sha>`; source runs use channel `local`, so the two never share a background server or database.
- Every server process takes an exclusive lock on its database (`packages/cli/src/server-process.ts`); a second server on the same data dir fails fast instead of resuming the first one's sessions.
- Clients evict a registered background service only after it has failed every health probe for 30s (`packages/client/src/service-timing.ts`).
- Session history keeps decoded messages between model steps (`packages/core/src/session/history.ts`).
- AI SDK streams pass an abort signal owned by the stream scope (`packages/core/src/aisdk.ts`); a silent model stream fails after `PLASMA_STREAM_IDLE_TIMEOUT_MS` (default 10 min).
- The session ID is its own trailing instruction block, so the prompt prefix stays cacheable across sessions.
- The agent's scratch tmp dir is `<tmpdir>/plasma-<uid>`, mode 0700.
- Ctrl+C interrupts the running session with a single press regardless of prompt focus, including while a dialog is open; Escape closes or backs out of dialogs without interrupting.
- Ctrl+C also stops tool execution, foreground subagents and retry waits; an end-to-end interrupt suite lives in `packages/core/test/session-interrupt.test.ts`.
- Compaction keeps its verbatim tail within `keep` tokens, refuses a checkpoint that cannot fit the model window, stops re-compacting when it cannot make progress, and can summarize with the compaction agent's own model.
- Subagents: wall-clock timeouts, model tiers (`model_tiers`), a `subagent_cancel` tool, and every child busy period reported to the parent.
- MCP servers from the global config are shared across locations. `patches/effect@4.0.0-rc.112.patch` backports the RcMap release fix (Effect-TS/effect#7516); drop it when Effect is upgraded past rc.113.
- Undo/redo never overwrite files changed after the turn, serialize with prompt admission, and bound snapshot git. Snapshot repositories are pruned past a retention window.
- No build/plan agents: one primary agent (ID `build`, shown as "Plasma"); the Plan plugin is removed. There is no ask mode: `Permission` evaluates every rule that resolves to `ask` as `allow` for all sessions and `deny` still wins; only a plugin `permission.evaluate` hook can still set `ask`. The config key `permission_mode` is ignored, Shift+Tab is unbound and `agent.cycle` is unbound by default. New session IDs use the prefix `pl_` (same descending body as upstream `ses_`); `Session.ID` accepts both, and `pl_` sorts before `ses_`, so newer sessions still list first. `patches/@effect%2Fplatform-node-shared@4.0.0-rc.112.patch` keeps an error listener on child stdin so a late EPIPE is not an uncaught error.
- Permission rejections return the user's feedback to the model; configured `ask` rules take precedence over saved approvals.
- Providers: `chunkTimeout`/`timeout` are honored on native routes; one invalid model no longer drops a configured provider; OpenAI-compatible providers on localhost list their models; LM Studio, Ollama and vLLM are probed only when configured; `x-opencode-*` headers go only to OpenCode gateways.
- The model catalog is the bundled models.dev snapshot unless fetching is enabled.
- Client (`packages/client`): linear-time SSE parsing and a bounded message window.
- TUI: the Rust client replaces upstream's TUI. It has no runtime grammar downloads (syntax sets are compiled in), reports clipboard writes honestly (OSC 52 is reported as unconfirmed), enables mouse reporting only for the wheel in fullscreen mode (`terminal.screen`), and has a `terminal.kitty_keyboard` toggle. See [the terminal interface](tui-interfaces.md).
- CLI: `plasma db vacuum`, `plasma session prune`, `plasma session rename`.

Further divergences are listed per commit in `git log upstream/v2..main`.

## Evaluating upstream changes

1. `git fetch upstream v2`
2. `git log --oneline main..upstream/v2 -- packages/{core,server,cli,client,protocol,schema,util,ai,plugin,codemode}` shows the changes that can matter. `packages/tui`, `packages/theme`, `packages/merman` and `packages/latex` are left out on purpose.
3. Skip commits that only touch removed surfaces (table above), including the upstream TUI.
4. Upstream code still says `opencode`. Rename it before bringing it in: `git worktree add ../upstream-renamed upstream/v2`, then `bun script/rename.ts ../upstream-renamed` and commit there. Merge that commit, or for a single upstream commit `X`, rename worktrees at `X^` and `X` and apply the diff between them. Lines that upstream changed and that contain a renamed name conflict; resolve them by keeping upstream's change with the plasma names. If the change adds a name an outside service owns, add it to the `keep` list in `script/rename.ts`. Never run the script on this repository itself: its docs name `opencode` on purpose.
5. Run `bun install --frozen-lockfile && bun run fix:dependencies && bun run check` and the package tests. If the protocol changed, also run `cargo test --workspace` from the repository root.
6. If a change reintroduces a removed dependency direction (for example core importing a deleted package), move the needed piece into a retained package instead of restoring the deleted one.
