# Upstream: Monocode

This package was imported from Monocode as a snapshot and is now branded and released as Supercode. This file retains historical names and paths for attribution and provenance; current build and installation instructions live in [README.md](README.md).

| | |
|---|---|
| Upstream repository | https://github.com/hardbeat920/monocode |
| Pinned commit | `3e37ad3c00bde790813473dfa7911160edc1339a` (2026-10-15) |
| License | MIT, Copyright (c) 2026 Nick — `LICENSE` preserved verbatim |
| Notices | `NOTICE` preserved verbatim (provider trademarks belong to their owners; Monocode is not affiliated with them) |
| Import method | Snapshot: the tree at the pinned commit was copied without upstream git history. Re-importing the upstream tree through a subtree-style pull is the future sync mechanism. |
| Local history | None. Upstream commits are not vendored; the pinned commit is the only reference. |

## Sync guidance

A future sync diffs this tree against the pinned commit (or its successor), replays the ledger, and resolves conflicts by keeping the deviations below that still apply. The provenance check is:

```bash
diff -rq --exclude=.git --exclude=node_modules --exclude=dist --exclude=build --exclude=target \
  --exclude=coverage --exclude=.turbo --exclude=playwright-report --exclude=test-results --exclude=logs \
  <monocode checkout at the pinned commit> packages/gui
```

At import time (U1) the output is exactly:

```
Files <upstream>/README.md and packages/gui/README.md differ
Files <upstream>/package.json and packages/gui/package.json differ
Files <upstream>/src/app/hooks/useMonoHabits.test.ts and packages/gui/src/app/hooks/useMonoHabits.test.ts differ
Files <upstream>/src/features/inbox/model/inboxMedia.ts and packages/gui/src/features/inbox/model/inboxMedia.ts differ
Files <upstream>/src/features/sessions/ui/AgentTranscript.copy.test.ts and packages/gui/src/features/sessions/ui/AgentTranscript.copy.test.ts differ
Files <upstream>/src/features/sessions/ui/SessionPaneScroll.test.ts and packages/gui/src/features/sessions/ui/SessionPaneScroll.test.ts differ
Files <upstream>/src/features/settings/model/appearance.test.ts and packages/gui/src/features/settings/model/appearance.test.ts differ
Files <upstream>/src/platform/tauri/fs.ts and packages/gui/src/platform/tauri/fs.ts differ
Files <upstream>/tsconfig.json and packages/gui/tsconfig.json differ
Files <upstream>/vitest.config.ts and packages/gui/vitest.config.ts differ
Only in <upstream>: package-lock.json
Only in packages/gui: README.upstream.md
Only in packages/gui: UPSTREAM.md
Only in packages/gui: test
```

The four `.test.ts` files carry a single `// oxlint-disable no-restricted-globals` line each; the other differences are the ledger rows below.

Later units append their own rows and extend that list; the diff must never grow silently.

## Divergence ledger

| Area | Change | Reason | Verification |
|---|---|---|---|
| Package identity | `monocode-desktop` → `@supercode/gui`; `private: true`; version `2.0.18` (matches sibling packages); `type: module` and the MIT license kept | repository workspace convention (`packages/remote-ui/package.json`) | root `bun install` resolves the workspace |
| Lockfile | `package-lock.json` deleted; the root `bun.lock` is the only lockfile | one package manager and one lockfile per repository | provenance diff; `bun install` green |
| Dependency pins | upstream ranges pinned to exact versions (taken from upstream's lockfile unless noted); catalog references for `react`, `react-dom`, `remend`, `@types/node`, `@types/react`, `@playwright/test`, `@tailwindcss/vite`, `tailwindcss`, `typescript`, `vite`, `@tsconfig/bun`, `@typescript/native-preview` | `bunfig.toml` requires exact versions and refuses releases younger than 3 days; the repository prefers catalog versions for shared devDependencies | every pin checked against npm publish dates (all older than 3 days); `bun install` green |
| Undeclared imports | added direct dependencies for modules the source imported without declaring them: `@codemirror/autocomplete`, `commands`, `language`, `state`, `view`, `@lezer/common`, `mermaid`, `unified`, `@types/hast` | upstream relied on npm hoisting transitive and peer dependencies; Bun installs them differently and `tsgo` failed with 37 `TS2307` "cannot find module" errors | `bun run --cwd packages/gui typecheck` exit 0 |
| Duplicate package instances | `@codemirror/commands` 6.11.1, `@codemirror/language` 6.13.1, `@codemirror/state` 6.7.6, `@codemirror/view` 6.43.14, `@lezer/common` 1.5.3 pinned (the newest versions Bun already resolved for the ranges) | two copies of a package make `EditorView`/`StateField`/`AnnotationType` types structurally incompatible (`TS2322`/`TS2345`) | typecheck exit 0; one instance per package in `node_modules/.bun` |
| Build script | `"build": "tsc && vite build"` → `"vite build"`; added `"typecheck": "tsgo --noEmit"` | this repository never runs `tsc` directly and keeps typecheck out of the build (recorded plan decision) | `bun run --cwd packages/gui build` exit 0; `typecheck` exit 0 |
| Check scripts | upstream `check`, `check:web`, `check:rust` removed (npm-run wrappers around `tsc`/`cargo`) | replaced by the repository gates: package `test` + `typecheck`; the native half is documented below | n/a (scripts removed) |
| tsconfig | upstream `tsconfig.json` and `tsconfig.node.json` kept; `include` extended from `["src"]` to `["src", "test"]` | so the package-level tests are typechecked too | `typecheck` exit 0 |
| tsgo lib mismatch | `readBinaryFile` (`src/platform/tauri/fs.ts`) and the inbox media cache/`fetchInboxMedia` (`src/features/inbox/model/inboxMedia.ts`) narrowed from `Uint8Array` to `Uint8Array<ArrayBuffer>` | tsgo's bundled `lib.dom.d.ts` types `BlobPart` as `ArrayBufferView<ArrayBuffer> \| ArrayBuffer`, while TypeScript 5.8's lib accepts `ArrayBufferLike`; upstream's `tsc --noEmit` accepted the old signatures. Type-only change: both functions already build ArrayBuffer-backed arrays | `typecheck` and `vite build` exit 0 |
| Vitest config | `include` extended with `test/**/*.test.ts` | package-level tests live outside `src/` | bounded runs in the baseline below |
| Lint | one `// oxlint-disable no-restricted-globals` line added to each of 4 upstream test files that reflect over globals (Proxy traps, global mocking) | the repository's oxlint gate rejects `Reflect`, and the rule's own message says to suppress it for genuine reflection. The alternative — a root `.oxlintrc.json` override for the package's tests — would change repository-wide lint configuration outside this import | `bun run lint` exit 0 |
| Test runner | `test` stays `vitest run` instead of this repository's `bun test` | the upstream suite is 484 Vitest files; converting it is not part of the import | 13 upstream files + the boundary test pass (baseline below) |
| Formatting | upstream formatting kept as-is; the tree is not reformatted to Prettier `{ semi: false, printWidth: 120 }` | reformatting 1336 files would destroy the provenance diff against the pinned commit | provenance diff lists no unexpected files |
| README | upstream `README.md` renamed `README.upstream.md`; a new `README.md` orients the monorepo reader | documentation convention (upstream text preserved verbatim next to it) | provenance diff |
| Package exports | no `exports` map added | the package is a Vite/Tauri application (entry `index.html`), not a library; add one when something imports it | n/a |
| Repository automation | upstream `.github/` copied as-is | inert: GitHub only reads `.github/` at the repository root; U2 decides whether it stays | n/a |
| Agent surface | unchanged at import: still Monocode's CLI harnesses, provider catalogs and host | the Supercode harness entry replaces them in U3-U5; U2 removes the non-retained providers and the host | n/a (follow-up work) |
| Policy documents | `AGENTS.md`, `docs/upstream.md`, `README.md`, `docs/plans/2026-10-13-002-feat-remote-control-plan.md` amended in this repository, not in the package | the fork would otherwise contradict the stated TUI-first policy | this repository's diff for the import commit |

## Divergence ledger — U2 (trim to the preserve-set)

U2 removes the nine non-retained CLI providers, the SSH remote host, and the provider-specific halves of the shared seams. The preserved shape is: projects, session tabs and splits, editor, terminal, diffs, git/worktrees, the `HarnessAdapter` contract and its transports, and the native capabilities (pty, git, worktrees, filesystem).

| Area | Change | Reason | Verification |
|---|---|---|---|
| Harness seam | `HarnessId`, `HARNESSES`, `HARNESS_LABEL`, `HARNESS_TITLE` narrowed to `claude`, `codex`, `opencode`; `harnessSupportsAttachments` deleted (its only false case was `fx`) | the registry is the seam: narrowing the union makes every dangling reference a type error instead of a silent dead path | `bun run --cwd packages/gui typecheck` exit 0; the compiler enumerated the fallout |
| Provider adapters | deleted `src/integrations/harness/providers/{antigravity,cursor,devin,fx,grok,hermes,omp,pi}` (74 files) and their exports in `src/integrations/harness/index.ts` | not in the preserve-set; `opencode` stays until U3 replaces it | typecheck; provenance diff |
| Registration | `register.ts` registers `claude`, `codex`, `opencode` only | one registration point for the seam | registry-closure test (below) |
| Registry closure | `registry.test.ts` gained "registers exactly the expected provider set": `HARNESSES`, the registered adapter ids and `listHarnesses()` must all equal `claude/codex/opencode`, and every listed id must be live | a removal cannot silently leave a dangling reference; this is the assertion the trim's plan asks for | `bun run --cwd packages/gui test src/integrations/harness/core` — 12 files, 185 tests passed |
| Binary resolution | `child.ts` resolver map and `availability.ts` probe map reduced to three entries; per-provider resolvers, candidate-name tables, identity predicates and login args removed | they existed only for the removed providers | typecheck; `cargo check`, `cargo clippy -D warnings` exit 0 |
| Model catalog | provider entries, `DEFAULT_MODEL_ID`, `HARNESS_ORDER` and the per-provider default-model branches in `features/sessions/model/models.ts` reduced to the kept set | a catalog entry for a removed provider is a dead path in the model picker | typecheck; `models.test.ts` |
| Provider surfaces | `PiUsage` chip and `piUsage` model deleted; Devin branches removed from `rateLimits`, `rateLimitsFetch`, `rateLimitsCache`, `providerAccountIdentity`, `providerAccounts` (account list `claude`/`codex`), `harnessUpdates` (updatable set), `UsageFooter`, `UsageProviderChip`, `ProviderAccountUsage`; `extraUsageBalance` (Devin-only) removed | usage chips and provider-account surfaces that only make sense with the removed set | typecheck |
| Skills | per-provider skill roots (cursor, pi, omp, fx, grok, hermes, antigravity, devin) removed from `src-tauri/src/skills.rs`; `SkillSource`/`DiscoveredSkill.source` unions narrowed to agents/claude/codex/opencode/monocode | the roots belong to the removed CLIs | `cargo clippy --workspace --all-targets -- -D warnings` exit 0 |
| Session repair paths | Cursor subagent recovery and omp interjection repair removed from `sessionStore`/`fs.rs` (Rust commands `omp_session_interjections`, `omp_active_assistant_texts` and their helpers/tests deleted) | both repairs decode the removed providers' own transcripts | `cargo check --all-targets` exit 0; typecheck exit 0 |
| SSH remote host | deleted `host/**` (45 files), `docs/remote-access.md`, `scripts/test-remote-ssh.py`, the `host:*`/`test:host` package scripts, `src-tauri/src/{remote.rs,remote_ssh.rs,ssh_askpass.rs,remote_bootstrap.sh,remote_bootstrap.ps1}`, their registrations in `lib.rs`, the `RemoteConnections` state and the `ssh_askpass` entry point in `main.rs` | the SSH remote host is not carried (origin scope boundary: the repository's own remote packages are the single remote path) | `cargo check --all-targets`, `cargo clippy -D warnings` exit 0 |
| SSH client surface | **Retained for now**: `src/features/connections/**` and its `remote_*` command calls still exist, with its provider list narrowed to the kept set. The Rust commands it calls were deleted with the host, so the surface is inert until it is removed | removing it touches `App.tsx`, `Sidebar.tsx` and `ProjectRail.tsx` in ~90 places; leaving the tree compiling and coherent was preferred over a half-deleted client. This is the largest remaining U2 item | typecheck exit 0; the dangling calls are `invoke()` strings, so nothing is type-checked — recorded here rather than claimed fixed |
| SSH remote Rust side — **reverted** | the two rows above are superseded for the Rust half: `src-tauri/src/{remote.rs,remote_ssh.rs,ssh_askpass.rs,remote_bootstrap.sh,remote_bootstrap.ps1}` are back verbatim from the pinned commit, together with `host/windows-acl.ps1` (the one remaining `include_str!` input of `remote_ssh.rs`, so the crate compiles) and their `lib.rs` `mod`/`.manage(RemoteConnections::default())`/`invoke_handler`/`RunEvent::Exit` registrations plus the `main.rs` `ssh_askpass::maybe_run()` entry point. The rest of the U2 deletion stands: the other 44 `host/**` files, `docs/remote-access.md`, `scripts/test-remote-ssh.py` and the `host:*`/`test:host` package scripts stay deleted | the retained `src/features/connections/**` TS surface needs its `remote_*` commands, so the feature works again as upstream; removing the feature (Rust side plus the `remote_*` calls in `App.tsx`, `Sidebar.tsx` and `ProjectRail.tsx`) belongs to the deferred extras/connections trim | `cargo check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test` (592 passed, 1 ignored) exit 0; `bun run --cwd packages/gui typecheck` exit 0; `bun run --cwd packages/gui test -- src/features/connections`: 12 files, 80 tests passed |
| Provider-trim fallout in the retained surface | `RemoteSession.test.ts` "keeps a new session on its selected remote provider" fixture moved from the removed `cursor` provider to `claude` (host descriptor `providers: ["codex","claude"]`, catalog `claude:sonnet-5`) | `cursor` is no longer a `RemoteProvider`, so `requireHostDescriptor` rejected the fixture descriptor and the create command was never dispatched | same connections suite run as the row above |
| Other Rust trims | Cursor MCP config branches (`mcp.rs`), the Cursor external-editor definition (`external_editor.rs`), the Pi npm/self-update mappings (`harness_updates.rs`), the Cursor test fixture (`session_store.rs`) | per-provider handling for removed providers | `cargo clippy -D warnings` exit 0 |
| Cargo dependencies | none dropped: every declared dependency is still reachable (`rusqlite` is used by `session_store.rs`, `mono_transcript.rs`, `notes.rs`, `worktrees.rs`, `artifacts.rs`, `automations.rs`, `control.rs`, `codex_mono_store.rs`) | dropping a still-used dependency would break the build; `cargo check`/`clippy` are the arbiters | `cargo clippy --workspace --all-targets -- -D warnings` |
| Extras (Monos, inbox, notes, orchestration, quick composer, `/operator`, provider-account surfaces) | **Not removed in this unit.** The provider-account and usage surfaces that only served removed providers were trimmed (above); the extras themselves remain | each is wired through `App.tsx`/`Sidebar.tsx` and shares `session.ts` block types; they are separate trims, not a grep. Recorded here so the next unit starts from the truth | `find src/features -maxdepth 1 -type d` still lists monos, inbox, notes, orchestration, quick-composer, agent-app |

## Divergence ledger — U3 (Supercode harness entry)

This surface is **ours**, not an upstream adaptation: upstream Monocode's agent surface was its own harness adapters (claude, codex, opencode, …). The Supercode entry replaces the deleted `opencode` provider and is the default harness.

| Area | Change | Reason | Verification |
|---|---|---|---|
| Provider entry | created `src/integrations/harness/providers/supercode/`: `supercodeEndpoint.ts` (discovery + HTTP Basic), `supercodeTransport.ts` (the `@supercode/client` wrapper and durable-log → `HarnessEvent` frame), `supercodeCatalog.ts` (server-reported providers/models → UI catalog), `supercodeAdapter.ts` (the `HarnessAdapter` implementation and registration) | the GUI must drive real Supercode sessions with the server as the only executor | `bun run --cwd packages/gui typecheck` exit 0 |
| Harness seam | `HarnessId`/`HARNESSES`/labels/titles now `supercode` (first), `claude`, `codex`; `opencode` removed from the union, catalog, rate-limit and update surfaces | `opencode` existed only as the transport template, now reused | typecheck; registry-closure test |
| Registration | `register.ts` registers Supercode first, then claude and codex; claude/codex adapters untouched | Supercode is the default entry, the CLI harnesses stay secondary | `registry.test.ts` "registers exactly the expected provider set" |
| Dependency | `@supercode/client` added to `packages/gui/package.json` (`workspace:*`) | clients reach the server only through the generated client | root `bun install` exit 0 |
| Discovery | explicit URL/password first, else the native `supercode_service_endpoint` command (service registration file); absent server is an explicit `none` state, never a fabricated list | the same discovery every other client uses; the GUI never starts a server | unit tests in `supercodeAdapter.test.ts` |
| Not implemented yet | `generateTitle` (sessions are named from the first prompt instead) and the extended activity mapping (tool rows beyond text, reasoning and status are not surfaced yet) | they need the session-surface work (U4) and a live server; stated here rather than claimed | the transport maps `session.text.delta` / `session.reasoning.delta` / `session.execution.*`; `supercodeAdapter.test.ts` |

### Verification baseline (U3, 2026-10-16)

```
$ bun run --cwd packages/gui test src/integrations/harness/providers/supercode src/integrations/harness/core
 Test Files  12 passed (12)
      Tests  187 passed (187)
```

`bun run --cwd packages/gui typecheck` → exit 0.

Connectivity probe against a real headless server (isolated `XDG_*` + `SUPERCODE_DB`, `serve --stdio --port 0`, stdin held open):

```
GET /api/info      → 200 {"version":"local","pid":…,"urls":["http://127.0.0.1:61569"],…}
GET /api/session   → 200 {"data":[],"cursor":{"previous":null,"next":null}}
GET /api/provider  → 200 {"location":{…},"data":[]}
```

This proves the endpoint, Basic auth and the endpoints the transport calls; it does **not** run the GUI or drive a session through `@supercode/client` (that needs a browser/Tauri run, and the adapter tests use a stub transport by design).

### Fixes after verification (2026-10-16)

| Finding | Fix | Verification |
|---|---|---|
| `cargo test` red with 5 provider-fixture failures (gate report) | `harness.rs`: fixtures switched to retained CLIs (`claude`), removed the antigravity/hermes/devin version branches, the antigravity override guard, the `~/.grok/bin` search path and the opencode override case; the reap assertions no longer name removed providers | `cargo test` → **579 passed, 0 failed**; `cargo clippy --workspace --all-targets -- -D warnings` exit 0 |
| Adapter interrupted live server sessions (stop/forget on idle park, tab detach, window close) | `sendTurn` now stays pending until the server reports the turn settled; `stopSession`/`forgetSession` detach locally only and never interrupt; `cancelTurn` remains the explicit user stop | `supercodeAdapter.test.ts` (turn stays pending until `settle`, no interrupt on stop/forget) |
| Server session id never persisted | the adapter emits `session.providerBound` when it creates a server session | `supercodeAdapter.test.ts` asserts the first forwarded event |
| Approval replies could route to the wrong session | `respondApproval` now uses its `sessionId` argument | `supercodeAdapter.test.ts` |
| Model silently dropped | the chosen model is passed to `session.create` (the prompt API is flat and takes no model) | `supercodeAdapter.test.ts` |
| Text mapping targeted event types the durable log never emits | `toHarnessEvent` now maps `session.text.delta` / `session.reasoning.delta` / `session.execution.*` from the real `data` payloads; `isTurnSettled` drives turn completion | `supercodeTransport` mapping is exercised through the adapter tests |
| Package suite red (named files: rate limits, SettingsView, quick-composer defaults) | Devin/OpenCode cases removed from `rateLimits.test.ts` and `rateLimitsFetch.test.ts`; the OpenCode binary-override and picker-visibility assertions in `SettingsView.test.ts` narrowed to retained providers; `quickComposerDefaults.test.ts` fixtures moved to retained providers; `CursorSubagentRecovery.test.ts` deleted with the feature | those files pass; the wider fixture sweep that followed touched 20 files and deleted 3 cases whose subjects no longer exist — **the suite is green as of the second pass below** |

## Native half (Rust/Tauri)

`src-tauri/` and `Cargo.toml` stay outside the Bun and turbo pipelines by design: `bun install` does not own them, `bun turbo typecheck`/`test` do not reach them, and this repository has no other Rust precedent. The upstream gates for the native half remain the reference:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test
```

and `bun run --cwd packages/gui tauri dev` / `tauri build` for the shell itself. None of that was run during the import (see the baseline). U2 trims the Rust provider modules and is where these gates must be exercised.

## Verification baseline (U1, 2026-10-16)

Environment: macOS (darwin), Bun 1.4.2, Node v22.22.0 (mise), tsgo 7.0.0-dev.20251207.1, Vitest 3.2.7, Vite 7.3.6. `bun install` reached the network. Later units append their own ledger rows and baseline runs below.

### `bun install` (repository root)

```
bun install v1.4.2 (744846f84)
Resolving dependencies
Resolved, downloaded and extracted [1627]
Saved lockfile

$ bun run --cwd packages/core fix-node-pty
$ bun run script/fix-node-pty.ts

187 packages installed [8.41s]
```

Exit 0. Two later runs (after the undeclared imports and the dedupe pins were added) resolved 24 and 0 new packages respectively, both exit 0. `bun install --frozen-lockfile` also exits 0 with no changes, so the committed lockfile is complete.

### `bun run --cwd packages/gui typecheck`

```
$ tsgo --noEmit
```

Exit 0, no diagnostics. The first run of the imported tree reported 94 errors — 37 `TS2307` (undeclared modules), 53 `TS7006` (implicit `any` downstream of those), 4 `TS2322` (`Uint8Array` vs `BlobPart`) — all resolved by the ledger rows above, in particular the `Uint8Array<ArrayBuffer>` narrowing.

### `bun run --cwd packages/gui test test/import-boundaries.test.ts`

```
$ vitest run test/import-boundaries.test.ts

 RUN  v3.2.7 /Users/rhighs/repos/supercode/packages/gui

 ✓ test/import-boundaries.test.ts (3 tests) 299ms

 Test Files  1 passed (1)
      Tests  3 passed (3)
```

Exit 0.

### `bun run --cwd packages/gui test src/integrations/harness/core`

```
$ vitest run src/integrations/harness/core

 RUN  v3.2.7 /Users/rhighs/repos/supercode/packages/gui

 ✓ src/integrations/harness/core/shellIntent.test.ts (13 tests) 6ms
 ✓ src/integrations/harness/core/child.test.ts (10 tests) 160ms
 ✓ src/integrations/harness/core/preview.test.ts (20 tests) 8ms
 ✓ src/integrations/harness/core/auth.test.ts (7 tests) 166ms
 ✓ src/integrations/harness/core/acpSubagents.test.ts (9 tests) 25ms
 ✓ src/integrations/harness/core/fileAttachments.test.ts (21 tests) 15ms
 ✓ src/integrations/harness/core/applyBatch.test.ts (4 tests) 142ms
 ✓ src/integrations/harness/core/streamText.test.ts (11 tests) 4ms
 ✓ src/integrations/harness/core/jsonRpc.test.ts (4 tests) 10ms
 ✓ src/integrations/harness/core/commitMessage.test.ts (7 tests) 7ms
 ✓ src/integrations/harness/core/abortTextPrompt.test.ts (1 test) 4ms
 ✓ src/integrations/harness/core/apply.test.ts (70 tests) 24ms
 ✓ src/integrations/harness/core/registry.test.ts (20 tests) 61ms

 Test Files  13 passed (13)
      Tests  197 passed (197)
```

Exit 0. This is a bounded sample of the upstream suite (the contract seam U3 builds on), not the whole suite.

### `bun run --cwd packages/gui build`

```
✓ 3614 modules transformed.
...
dist/mono-chat.html                                            0.96 kB │ gzip:   0.46 kB
dist/quick-composer.html                                       1.24 kB │ gzip:   0.57 kB
dist/index.html                                                3.86 kB │ gzip:   1.32 kB
...
(!) Some chunks are larger than 500 kB after minification. ...
✓ built in 9.47s
```

Exit 0. All three HTML entrypoints (`index.html`, `quick-composer.html`, `mono-chat.html`) produce build output. The chunk-size warning is upstream behavior.

### `bun run --cwd packages/gui dev` (dev server smoke check)

```
$ vite --port "5199" --strictPort

  VITE v7.3.6  ready in 146 ms

  ➜  Local:   http://localhost:5199/
```

`GET /` → 200, `GET /quick-composer.html` → 200, `GET /mono-chat.html` → 200. The server was stopped after the check; no page was exercised in a browser.

### Repository gates (root)

```
$ bun run lint
$ oxlint
Found 0 warnings and 0 errors.
Finished in 453ms on 3771 files with 1 rules using 10 threads.
```

```
$ bun turbo typecheck --filter=@supercode/gui

   • Packages in scope: @supercode/gui
   • Running typecheck in 1 packages
@supercode/gui:typecheck: cache miss, executing 4e3173817f3ca583
@supercode/gui:typecheck: $ tsgo --noEmit

 Tasks:    1 successful, 1 total
  Time:    2.959s
```

```
$ bun run check
$ bun run lint && bun run check:plugins && bun run typecheck
$ oxlint
Found 0 warnings and 0 errors.
Finished in 453ms on 3771 files with 1 rules using 10 threads.
$ biome check .
Checked 21 files in 470ms. No fixes applied.
$ bun turbo typecheck --concurrency=3
   • Packages in scope: @supercode/ai, @supercode/browser, @supercode/cli, @supercode/client, @supercode/codemode, @supercode/control, @supercode/core, @supercode/gui, ... 
   • Running typecheck in 26 packages
@supercode/gui:typecheck: cache hit, replaying logs 4e3173817f3ca583
@supercode/gui:typecheck: $ tsgo --noEmit
...
 Tasks:    26 successful, 26 total
Cached:    25 cached, 26 total
  Time:    1.191s
```

Exit 0. `bun turbo test` reaches the package's Vitest suite through the same wiring; that full-suite run is not part of this baseline.

### Not verified in this environment

- The Tauri/Rust native half was not run in the first pass; the second pass below ran `cargo fmt --check`, `cargo clippy`, `cargo test` and a debug `tauri build`.
- The Playwright browser suite (`test:browser`, `tests/browser/**`): skipped on purpose.
- Any browser-rendered behaviour: the dev-server check proves the server serves the entrypoints, not that the app works in a browser; the transport probe proves the server path the app uses.

## Second pass (2026-10-16) — closing the first landing

The first landing left a red suite, a stub text-prompt path and no native discovery. This pass closed them; every claim below was run in this repository.

| Area | Change | Evidence |
|---|---|---|
| Text prompts | `runTextPrompt` implemented (side-question threads): real resumable server session, streamed `message.delta` collection, abort and timeout handling | `supercodeAdapter.test.ts` — 11 tests, including 2 new (fresh session, continued thread) |
| Discovery | Native `supercode_service_endpoint` command (`src-tauri/src/supercode_service.rs`): reads `~/.local/state/supercode/service-<channel>.json` (local, then stable), TCP-probes liveness, returns `None` when nothing is live so the UI shows a connect affordance | 4 new Rust tests; `cargo test` 596 passed / 0 failed |
| Stored settings | `harnessIds.ts` is the single source for the shipped harnesses; `projectProviders.normalize()` now drops ids this build no longer ships (`defaultHarness`, `models` keys, `hidden`) | `projectProviders.test.ts`, including a new case seeded with a stored `cursor`/`grok` entry |
| Test suite | Provider-trim fixture fallout fixed across 20 files (removed provider ids mapped to retained ones; three cases deleted with their subjects) | `bun run --cwd packages/gui test`: **447 files / 4760 tests, 0 failures** |
| Dependency drift | `@codemirror/view` pinned 6.43.14 → 6.43.8 and `@codemirror/state` 6.7.6 → 6.7.1 (the imported commit's locked versions). Attribution: the unmodified upstream tree passes the two file-pane suites 16/16 on its versions, and swapping only these two packages into it reproduces the fork's failure exactly | `FilePaneNavigation` and `FilePaneLineEndings` now pass |
| Rust hygiene | `cargo fmt` applied; `cargo fmt --check` clean | `cargo fmt --check` exit 0 |
| SSH remote client | Rust side restored so the retained `connections/**` surface is not a dead path: `remote.rs`, `remote_ssh.rs`, `ssh_askpass.rs`, the bootstrap scripts, `host/windows-acl.ps1` and the `lib.rs`/`main.rs` registrations | `cargo test` 596/0; `src/features/connections` 80 tests |
| Builds | Web (`vite build`) and the debug desktop binary (`tauri build --debug --no-bundle` → `target/debug/monocode`) both build | build output |
| End-to-end | `scripts/probe-supercode-server.ts` drives the adapter's own transport against a live server: connect → catalog (1 provider, 41 models) → MCP list (4 servers) → create a session → visible on the server → removed | probe run 2026-10-16: session `sc_eba162b4bffe2MJrtQjEmp7jfz` created, listed as visible, then removed |

Still open after this pass: `generateTitle` (sessions are named from the first prompt), the extended activity mapping (tool rows), the extras/connections trim (see the U2 ledger), and plan units U4–U10.

## Desktop rebrand and release setup (2026-10-17)

This pass supersedes the earlier statements that upstream naming, README, workflow copies, and artwork are retained. Historical evidence above is unchanged.

| Area | Change | Verification |
|---|---|---|
| Product identity | Desktop name `Supercode`, identifier `dev.supercode.gui`, native package/binary `supercode-gui`, library `supercode_gui_lib`; package, Cargo and Tauri versions aligned at `2.0.18` | release version check; Windows native build |
| Runtime naming | Frontend/native events, storage keys, private databases, environment variables, commands, module names, and worktree prefixes rebranded; Mono/Monos feature renamed Assistant/Assistants across the IPC boundary | frontend suite and native release tests |
| Storage | New app identifier and database filename isolate this app from upstream installations; no automatic data migration | native storage tests; separate Windows app identity |
| Artwork | New Supercode SVG/PNG mark, native ICO/ICNS/PNG set, installer sidebar, and Icon Composer source; obsolete compiled `Assets.car` removed | small-icon/light/dark inspection, icon container checks |
| Build hooks | Tauri invokes Bun, Windows build uses the installed MSVC toolchain, macOS build command added, unconfigured updater artifact generation disabled | Windows NSIS build; release config validation |
| Legacy SSH host | Retained SSH client can start a manually provisioned compatible host; removed the attempt to download unavailable upstream host packages | native remote tests |
| Documentation | GUI/root README now cover release installation and source setup on all desktop platforms; provider/build/security/contribution docs refer to this fork; original README/changelog remain available in git history | link and command review |
| Release automation | Removed inert nested workflow copies and upstream R2 updater helpers; added root `gui-release.yml`, version check/bump/staging scripts, `gui-v*` tag namespace, five native build jobs, license files and SHA-256 checksums | actionlint; local version and package staging checks |
| Attribution | Original MIT copyright/license preserved; NOTICE identifies third-party software; upstream names remain in provenance records only | source branding scan |

Local validation: repository `bun run check`; complete native release suite on Windows (520 passed, 1 existing ignored SSH-fixture test). Platform build results are recorded by the root GUI release workflow, not inferred from the Windows build.

## Divergence ledger — server-native harnesses (2026-10-18)

This supersedes the U3 statements that retained direct Codex and Claude adapters. The historical U3 entries remain as a record of the initial server-connection work; they are not the current ownership model.

| Area | Change | Reason | Verification |
|---|---|---|---|
| Harness authority | The desktop harness seam is a generic Supercode bridge plus an explicit server-harness marker. Direct Codex and Claude process hosts, protocol adapters, provider login/account/profile controls, and native ownership commands are removed. | The server is the sole executor and owns provider processes, profiles, authentication, and durable bindings. | `src/integrations/harness/core/registry.test.ts`, `src/integrations/harness/providers/supercode/{supercodeAdapter.test.ts,supercodeTransport.test.ts,serverHarnessDiscovery.test.ts,serverHarnessCapabilities.test.ts}`, and `bun run --cwd packages/gui typecheck` |
| Client lifecycle | The GUI hydrates an atomic server snapshot, durable replay, then live updates through `@supercode/client`; it does not locally infer provider-process ownership or resume work. | Reconnects must observe the same server session and interaction state as the TUI without creating a second provider run. | Supercode bridge and discovery tests above |
| Legacy desktop records | An unmarked historical local Codex or Claude record is transcript-only. It cannot create, bind, import a profile or resume identifier, or recover a server process. | Historical UI data must remain inspectable without becoming executable authority. | Server-harness discovery and session-store coverage |
| Recovery | The GUI renders server-derived readiness and `recovery-required` state. It never silently retries, replays, or resumes an uncertain provider delivery. | A client cannot safely know whether an interrupted provider process completed work. | Server state and bridge tests above |
## Divergence ledger — GUI parity U6 (2026-10-19)

This unit only removes the named promotions and local assistant creation entry points. See [trim-candidates.md](docs/trim-candidates.md) for component evidence and follow-up dependencies.

| Area | Change | Reason | Verification |
| --- | --- | --- | --- |
| Intro and creation | Removed `AssistantIntro`, its animation and local creation from the full rail, compact project picker, App callback and floating chat; kept a neutral empty section, existing local roster and conversations | avoid promotional detours and new GUI-owned assistants before server ownership exists | `AssistantRailSection.test.ts`, `FloatingAssistantChat.test.ts`, `floatingAssistant.test.ts`, `SidebarRename.test.ts` |
| GitHub promotion | Removed `GithubStarPrompt` in both rail footers, its stale dismissal state and promo-only TS/native star calls; GitHub authentication, issues/PR linking and work-item integration retained | star solicitation is not part of ordinary work | `SidebarRename.test.ts` tests both layouts and existing GitHub link interactions |
| Local assistant backup | Added explicit Settings > Assistants export: roster, SOUL.md, MEMORY.md, habits.json, topic notes and archived memory only. Save dialog cancellation reads nothing; native `assistant_export` uses the existing atomic writer (0600 on Unix; Windows uses the chosen directory's ACL) and never calls a server API. No transcript export yet | preserve existing local data and a safe opt-in file export while labeling ownership honestly | `assistantExport.test.ts` (cancel, full export, read failure); native `assistant::tests::local_export_uses_owner_only_permissions_and_does_not_touch_source` |

U6 validation on macOS: focused `bun run test -- …` (6 files, 138 tests), `bun typecheck`, `bun run build`, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --lib` (596 passed, 1 pre-existing ignored SSH fixture) all pass. Root `bun run check:biome` reports existing warnings only, no errors; it is not a claim that the full root gate or a live native app smoke test ran.

## Documentation and release-gate reconciliation (2026-10-19)

The README status table now separates inherited features, Supercode integration, legacy migration code and deferred work, and no longer calls the Supercode agent surface a follow-up. Earlier entries above stay as recorded; where they say Claude Code/Codex adapters, SSH or local assistants are retained, the README treats them as legacy migration code behind the server boundary, not supported alternatives.

| Area | Change | Verification |
| --- | --- | --- |
| AppImage host libraries | `test/appimage-host-libs.test.ts` runs `assert-appimage-host-libs.sh` against synthetic extracted trees (accepts a host-library layout; rejects bundled `libwebkit2gtk`, any bundled `.so`, the linuxdeploy GTK hook in a file or `AppRun`, and missing notices) and checks that `build:linux` repacks and the root `gui-release.yml` asserts before staging | `pnpm exec vitest run test/appimage-host-libs.test.ts` |
| Release gate | `test/release-gate.test.ts` runs `release.ts check` for matching, mismatched and unprefixed tags and checks the workflow gate: check job before builds, publish after every build, write permission only on publish, actions pinned to SHAs, no credential persistence | `pnpm exec vitest run test/release-gate.test.ts` |

Not verified: a real built AppImage on Wayland/X11 Intel/AMD hosts (missing-library errors, launch, editor styling, terminal, artifact hashes); updater signatures (disabled on Linux today); signing; running the release workflow; Coolify migration, backup, restore and prior-SHA rollback; HTTPS and post-release smoke. These need hardware, accounts or authorization this repository cannot supply.
