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
| Anomaly services | Console provider (`opencode.ai/console`), `models.opencode.ai` catalog fetch (opt-in only), MCP OAuth client metadata hosted on `opencode.ai`, update checks |

## Intentional divergences

- Binary is `ocl`; global data/config live under `ocl` XDG directories so this build never shares a database with an installed upstream `opencode`.
- Install from the repository (`./install.sh`); no release channels. Builds use channel `stable` and version `<pkg>+<sha>`; source runs use channel `local`, so the two never share a background server or database.
- Every server process takes an exclusive lock on its database (`packages/cli/src/server-process.ts`); a second server on the same data dir fails fast instead of resuming the first one's sessions.
- Clients evict a registered background service only after it has failed every health probe for 30s (`packages/client/src/service-timing.ts`).
- Session history keeps decoded messages between model steps (`packages/core/src/session/history.ts`).
- AI SDK streams pass an abort signal owned by the stream scope (`packages/core/src/aisdk.ts`); a silent model stream fails after `OPENCODE_STREAM_IDLE_TIMEOUT_MS` (default 10 min).
- The session ID is its own trailing instruction block, so the prompt prefix stays cacheable across sessions.
- The agent's scratch tmp dir is `<tmpdir>/ocl-<uid>`, mode 0700.
- Esc interrupts with a single press regardless of prompt focus.
- Esc also stops tool execution, foreground subagents, retry waits and pending permission/question prompts; an end-to-end interrupt suite lives in `packages/core/test/session-interrupt.test.ts`.
- Compaction keeps its verbatim tail within `keep` tokens, refuses a checkpoint that cannot fit the model window, stops re-compacting when it cannot make progress, and can summarize with the compaction agent's own model.
- Subagents: wall-clock timeouts, model tiers (`model_tiers`), a `subagent_cancel` tool, and every child busy period reported to the parent.
- MCP servers from the global config are shared across locations. `patches/effect@4.0.0-rc.112.patch` backports the RcMap release fix (Effect-TS/effect#7516); drop it when Effect is upgraded past rc.113.
- Undo/redo never overwrite files changed after the turn, serialize with prompt admission, and bound snapshot git. Snapshot repositories are pruned past a retention window.
- Permission rejections return the user's feedback to the model; configured `ask` rules take precedence over saved approvals.
- Providers: `chunkTimeout`/`timeout` are honored on native routes; one invalid model no longer drops a configured provider; OpenAI-compatible providers on localhost list their models; LM Studio, Ollama and vLLM are probed only when configured; `x-opencode-*` headers go only to OpenCode gateways.
- The model catalog is the bundled models.dev snapshot unless fetching is enabled.
- TUI/client: bounded render passes and message window, linear-time SSE parsing, no runtime grammar downloads, honest clipboard reporting, a Kitty keyboard toggle, transcript search, `/timeline`, `/context`, `/goal`, retry-now.
- CLI: `ocl db vacuum`, `ocl session prune`, `ocl session rename`.

Further divergences are listed per commit in `git log upstream/v2..main`.

## Evaluating upstream changes

1. `git fetch upstream v2`
2. `git log --oneline main..upstream/v2 -- packages/{core,server,tui,cli,client,protocol,schema,util,ai,plugin,theme,codemode}` shows the changes that can matter.
3. Skip commits that only touch removed surfaces (table above).
4. Cherry-pick or merge the rest, then run `bun install && bun run check` and the package tests.
5. If a change reintroduces a removed dependency direction (for example core importing a deleted package), move the needed piece into a retained package instead of restoring the deleted one.
