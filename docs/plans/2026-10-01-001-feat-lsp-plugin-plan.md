---
title: Opt-In LSP Plugin Plan
type: feat
status: active
date: 2026-10-01
---

# Opt-In LSP Plugin Plan

## Summary

Add a first-party, trusted in-repo LSP plugin that is absent until `lsp` configuration enables it. The plugin will expose one direct, symbol-oriented tool, maintain bounded local language-server clients, and append best-effort diagnostics to successful edits without making language-server failures fail the edit.

The first supported profile IDs are `pyright`, `ty`, and `rust` (which launches rust-analyzer), with Varco as the manual acceptance workspace. The work deliberately reuses Supercode's plugin, permission, location, and process boundaries rather than adding MCP, a Server API, or an LSP TUI surface.

---

## Problem Frame

Supercode still accepts LSP configuration and has `lsp` permission and TUI display affordances, but its former runtime was removed. Agents therefore have no local semantic navigation or type-feedback loop while working in a mixed Python/Rust repository such as Varco.

Restoring the old runtime unchanged would be unsafe and too broad: it eagerly enabled many servers, ran every matching server for a file, treated failures as empty results, had no idle/capacity policy, and exposed a raw position-oriented tool. This plan restores only the useful local language-server capability behind an explicit opt-in and bounded, agent-oriented contract.

---

## Requirements

- R1. The feature is a trusted, first-party Supercode plugin enabled only by explicit `lsp` configuration on a local location. Absent, `false`, or empty configuration exposes no `lsp` tool, starts no server, registers neither its after-hook nor receipt observer, and adds no post-edit work; a workspace-backed location remains unavailable in this first release.
- R2. The first release supports only the `pyright`, `ty`, and `rust` profiles (the latter launches rust-analyzer) well enough for Python and Rust analysis in Varco.
- R3. One direct `lsp` tool provides Serena-inspired symbol discovery, definition, references, implementations, hover, and diagnostics. It is not an arbitrary JSON-RPC proxy and does not add LSP-owned edits, rename, code actions, or workspace edits.
- R4. The tool returns bounded, deterministic, agent-readable results with workspace-relative `file:line:column` references, explicit ambiguity/no-match/unavailable states, and a meaningful truncation summary.
- R5. Servers start lazily per configured server and canonical analysis root, share concurrent startup, cache only current in-memory document-symbol and diagnostic state, stop when idle or disposed, and recover from a crash or timed-out request without treating an empty result as authoritative.
- R6. LSP activity has process-wide admission and queue limits appropriate for large Python/Rust workspaces. The implementation must distinguish an admission reservation from a portable OS-enforced RSS limit rather than claiming containment it does not provide.
- R7. On a local location, Supercode-controlled LSP document reads, analysis roots, and agent-visible locations use canonical paths inside the active project worktree (`Location.project.directory`), never the stored main-checkout canonical path. Server roots, document URIs, and returned locations cannot escape that worktree through `..`, symlinks, or encoded file URIs. This is an interface boundary, not a claim that an explicitly trusted local child process is OS-sandboxed.
- R8. For each contained, in-budget finalized target of a successful `edit`, `write`, or `patch` that matches exactly one enabled profile and whose receipt staging is admitted, a lock-time final-content receipt lets the plugin's `execute.after` hook synchronize the exact finalized revision, wait within the call's one bounded ancillary deadline for fresh target-file diagnostics, and append compact diagnostics only if that revision remains current. Staging saturation, timeout, denial, supersession, ambiguity, missing/unsupported diagnostics, or a server failure must preserve the successful mutation result without a false clean claim.
- R9. CI proves the behavior with a real fake stdio LSP server; it must not require Pyright, ty, or rust-analyzer to be installed.
- R10. With the selected LSP binaries pre-provisioned outside Supercode, an agent in the supplied Varco checkout can obtain correct Python symbol references, obtain a module symbols overview, use a Rust profile rooted at the Cargo workspace, and receive a type-error diagnostic in a successful mutation result.

---

## Scope Boundaries

- No MCP transport, MCP server, generic RPC bridge, Server `HttpApi`, Protocol route, generated Client surface, or external hosted service.
- No Serena runtime or source dependency. Serena supplies product and lifecycle prior art only; this implementation remains native Core code over standard LSP.
- No LSP panel, sidebar, background diagnostic UI, web documentation, or persistent telemetry.
- No automatic package-manager, `uvx`, `rustup`, npm, or network installation of server binaries. Missing binaries are reported as unavailable.
- No generic custom-server profile in the first release. An enabled unknown `lsp` entry is reported as unsupported and never spawned; a future custom profile needs an explicit language-ID contract and dedicated fixture coverage.
- No LSP-owned symbol-body replacement, rename, code action, `WorkspaceEdit`, safe-delete, or multi-file transactional mutation. Agents continue to use Supercode's existing edit/write/patch tools, which retain their permission, snapshot, and mutation semantics.
- No promise that a generic server has Pyright, ty, or rust-analyzer capabilities. Unsupported operations return an explicit unavailable result.
- No attempt to make project-local executable configuration untrusted or sandboxed. Like current local plugins and automation, explicitly enabled LSP configuration is a trusted local boundary; commands are passed as argv without a shell and never installed automatically.
- A local LSP process runs with the filesystem authority supplied by its local `Environment`; setting `cwd`, `rootUri`, and URI filtering limits Supercode's requests and output, not every filesystem open the child could make. OS-level containment is out of scope.
- The first release supports only local locations (`Location.workspaceID` absent). It does not advertise an LSP tool or start an LSP process for a workspace-backed location, because current `Environment.Files` deliberately has no workspace-native realpath/readlink capability for enforcing the path boundary.

### Deferred to Follow-Up Work

- A public plugin-host capability for controlled workspace reads, process lifecycle, config access, and execution authorization. The current public Effect plugin host intentionally does not expose those authorities.
- Additional curated language-server profiles, profile-specific readiness telemetry, and an intentionally reviewed custom-server policy with an explicit language-ID contract.
- A portable, platform-enforced sidecar RSS limit. This plan implements bounded admission and reservation bookkeeping, not a false cross-platform hard-memory guarantee.
- Workspace-backed LSP support after `Environment` gains a workspace-native canonical-path API and equivalent path-containment tests.
- LSP-driven refactors and `WorkspaceEdit` application after Supercode has a validated, permissioned, atomic multi-file mutation boundary.

---

## Context & Research

### Relevant Code and Patterns

- `packages/core/src/plugin/internal.ts` captures Core services for first-party Effect plugins. This lets an internal plugin use normal `Config`, `Environment`, `FileAccess`, and `Permission` services without expanding the public `@supercode/plugin` host API.
- `packages/core/src/config/plugin/formatter.ts` and `packages/core/src/config/plugin/entry-observer.ts` show the configuration-observer pattern: derive the effective high-priority config with `Config.latest`, update a scoped domain, and reload a transform when configuration changes.
- `packages/core/src/mcp/stdio.ts` is the process/lifecycle reference. LSP must use `Environment.Service.spawner` and `Environment.files`, not raw Bun process APIs or the global `AppProcess` command runner, so local placement and scope-owned process cleanup remain correct.
- `packages/core/src/tool.ts` and `packages/core/src/tool/AGENTS.md` establish that tool visibility is not authorization. The `lsp` leaf must call `Permission.Service.assert` with the canonical tool source; `options.permission` only filters the catalog.
- `packages/plugin/src/effect/tool.ts` provides the required two plugin seams: `ctx.tool.transform` registers the one tool and `ctx.tool.hook("execute.after")` can append to a completed `Tool.Result`.
- `packages/schema/src/config/lsp.ts`, `packages/core/src/config/normalize.ts`, and `packages/core/src/v1/config/migrate.ts` already preserve the top-level `lsp` setting. `packages/core/src/v1/config/lsp.ts` is legacy-only and must not become the new runtime's dependency.
- `packages/tui/src/util/tool-display.ts` and `packages/tui/src/util/permission.ts` already render LSP calls from `operation`, `path`, `line`, and `character`. The new input retains those fields, so no TUI source change is needed for the first release.
- `packages/core/src/tool/plugin/patch.ts` publishes file-edited events before its formatter pass, while a post-execution hook is too late to trust a disk reread after a later mutation. The plan therefore captures final formatted content under the existing mutation lock and reconciles that receipt after completion.
- The old runtime at `44b6938b2^` has reusable protocol/client, diagnostic, language, launch, and server decomposition in `packages/opencode/src/lsp/`, plus a fake LSP fixture and focused lifecycle tests. Its `lsp.ts` orchestration and raw `filePath`/position tool are not portable as-is: they use retired instance/config APIs, run every matching server, permanently blacklist failures, have no bounded admission/idle policy, and collapse errors into empty answers.

| Historical component | Treatment in this plan |
|---|---|
| stdio JSON-RPC, initialize/capability, document version, diagnostics, profile/root concepts | Port the protocol concepts and fixture behavior behind current Effect scopes and bounded adapters. |
| Rust workspace-root ascent | Keep the useful `[workspace]` ascent, bounded by the active worktree and strengthened with TOML parsing plus a Varco-shaped test. |
| raw `lsp` tool and broad operation list | Replace with one typed, symbol-first direct tool; omit call hierarchy, arbitrary RPC, and LSP edits. |
| eager matching-server launches, all-server aggregation, permanent failure blacklist | Do not port. Use one selected profile, lazy/restartable clients, explicit unavailable/busy outcomes, and bounded admission. |
| `launch.ts`'s 38 server recipes, package-manager installs, and release downloads | Do not port. Only execute user-configured or `true` default argv already available in the local environment; never fetch, install, compile, or invoke npm/gem/go/dotnet/rustup-style provisioning. |

### Institutional Learnings

- `docs/solutions/` has no applicable recorded learning. The extension-platform requirements document is related context only: this work remains a trusted in-repo integration, not the constrained-public extension tier.
- Tool registrations are location-scoped. A new process-wide pool must coordinate sidecar admission without making the `Tool.Service` registry process-global.
- Current project configuration and native plugins are trusted local automation. This plan preserves that boundary rather than implying a sandbox for configured language-server commands.

### External References

- Serena's application-layer symbol tools demonstrate useful agent-facing operations and output degradation, but they are not generic LSP APIs: [`symbol_tools.py`](https://github.com/oraios/serena/blob/d0f7f92631c23dc4c5ed0b5ccd35bc623b19a809/src/serena/tools/symbol_tools.py).
- Serena/SolidLSP's project manager and content-hash document-symbol cache motivate a warm, invalidated cache, not a persistent full-workspace index: [`ls_manager.py`](https://github.com/oraios/serena/blob/d0f7f92631c23dc4c5ed0b5ccd35bc623b19a809/src/serena/ls_manager.py), [`ls.py`](https://github.com/oraios/serena/blob/d0f7f92631c23dc4c5ed0b5ccd35bc623b19a809/src/solidlsp/ls.py).
- The LSP specification requires a document version to increase after every content change and defines advisory request cancellation: [LSP 3.17](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/).
- Serena's Pyright, ty, and rust-analyzer adapters demonstrate that profile-specific command, root, readiness, and diagnostic behavior must not be assumed uniform: [Pyright](https://github.com/oraios/serena/blob/d0f7f92631c23dc4c5ed0b5ccd35bc623b19a809/src/solidlsp/language_servers/pyright_server.py), [ty](https://github.com/oraios/serena/blob/d0f7f92631c23dc4c5ed0b5ccd35bc623b19a809/src/solidlsp/language_servers/ty_server.py), [rust-analyzer](https://github.com/oraios/serena/blob/d0f7f92631c23dc4c5ed0b5ccd35bc623b19a809/src/solidlsp/language_servers/rust_analyzer.py).

---

## Key Technical Decisions

### First-party internal plugin, with a private Core runtime capability

The LSP integration will live in `packages/core` as a first-party internal Effect plugin, not as a new public package and not as an HTTP/Protocol feature. A location-scoped LSP service and a process-wide admission pool provide controlled filesystem, local-process, and cleanup behavior; `packages/core/src/config/plugin/lsp.ts` uses `ctx.tool.transform` and `ctx.tool.hook("execute.after")` to make the user-visible behavior a plugin.

This is the smallest safe boundary. The public `@supercode/plugin/effect` host intentionally lacks Config, workspace process spawning, filesystem access, and `Permission.Service.assert`; making those authorities public would be a much larger capability and security design. No public Plugin API is added for this release.

| Surface | Change | Why |
|---|---|---|
| `@supercode/plugin` Effect host | None | The first-party plugin uses captured Core services; publishing process/filesystem/permission authority is out of scope. |
| Core `Permission.Service` | Add private `check` | Lets an ancillary completed-tool hook follow existing policy without prompting or changing the mutation outcome. |
| Core `FileMutation.Service` | Add private two-phase receipt observer | Preserves exact finalized mutation identity/content across the real after-hook race. |
| Schema / Protocol / Server / generated Client | None | Keep the existing `lsp` config wire shape; this is a local Core runtime feature, not an HTTP or client contract. |

### Keep the existing top-level `lsp` configuration

Do not move LSP configuration into generic plugin options. Keep the existing top-level `lsp` configuration and current normalization/migration path, because it already supplies the disabled-by-default behavior and survives legacy migration. The config plugin reads the highest-priority configured `lsp` value, reconciles the private LSP service, and reloads the tool catalog when availability changes.

The current runtime profile catalog lives in current Core code. Keep the dormant V1 config decoder and migration pass-through unchanged: it remains compatibility input, not the new runtime's profile registry.

| Effective configuration | First-release behavior |
|---|---|
| absent or `false` | No tool, client, hook work, or server process. |
| `true` | Enable the conservative defaults: `pyright` for Python and `rust` (rust-analyzer) for Rust. |
| non-empty object | Treat enabled named entries as an allowlist of `pyright`, `ty`, and `rust`. Every enabled entry supplies a non-empty argv; the selected profile supplies language/root behavior. |
| `ty` entry | Enable ty with its configured argv instead of silently falling back from Pyright. If both Python profiles are enabled, an LSP call must select a profile rather than aggregate ambiguous results. |
| `{ "pyright": { "disabled": true } }` object value | A valid no-op for that named profile; it never introduces or suppresses an implicit default, because defaults exist only for `lsp: true`. |

Keep the existing browser-safe Schema contract unchanged: an enabled configured entry already requires `command`. Current Core owns profile recognition and rejects an enabled unknown entry as unsupported. This keeps the runtime registry out of Schema, preserves the existing wire type, and avoids generated Client churn. Configuration changes invalidate the matching server/root generation and stop its client before the new generation can answer a request.

| Profile ID | Default argv | Extensions | Root markers, nearest first |
|---|---|---|---|
| `pyright` | `pyright-langserver --stdio` | `.py`, `.pyi` | `pyrightconfig.json`, `pyproject.toml` |
| `ty` | `ty server` | `.py`, `.pyi` | `pyproject.toml` |
| `rust` | `rust-analyzer` | `.rs` | `rust-project.json`, `Cargo.toml` |

These default argv values are used only by `lsp: true`; an object entry always uses its explicit `command`.

`rust` deliberately retains the dormant V1 configuration identifier; the executable is `rust-analyzer`. Do not add a second `rust-analyzer` config alias in this release.

For example, from the Varco worktree root, the acceptance config is an object allowlist, not an implicit install request. The `pyright` profile ID names Supercode's Python behavior; its explicit argv may point to the checkout's BasedPyright-compatible server:

```json
{
  "lsp": {
    "pyright": { "command": ["./.venv/bin/basedpyright-langserver", "--stdio"] },
    "rust": { "command": ["rust-analyzer"] }
  }
}
```

Selecting ty replaces the Python entry with `"ty": { "command": ["ty", "server"] }`. An enabled unknown profile is unsupported in this release rather than being treated as a generic LSP server.

### One direct, semantic tool rather than raw LSP or Code Mode

Register one direct `lsp` tool with `codemode: false` and the existing `lsp` visibility action. It keeps the established `operation`, `path`, `line`, and `character` input shape used by the TUI; positions are a 1-based precision escape hatch, not the primary interface.

The primary inputs are a project-relative path and a Serena-style symbol selector. The first operation set is `symbols`, `find`, `definition`, `references`, `implementations`, `hover`, and `diagnostics`.

| Operation | Primary resolution path | Compact result policy |
|---|---|---|
| `symbols` | `textDocument/documentSymbol` | Hierarchical overview with bounded depth; body text is omitted. |
| `find` | `workspace/symbol`, rooted by the supplied path's selected profile | Return bounded matching name paths and locations; ambiguous matches are listed, never guessed. |
| `definition`, `references`, `implementations`, `hover` | Resolve a unique symbol to a position; use explicit position only when needed | Return locations or hover text after capability and workspace filtering. |
| `diagnostics` | Current push cache, or pull diagnostics when the server advertises it | Return freshness status plus bounded target/workspace diagnostics. |

The tool does not forward arbitrary LSP methods, accepts no arbitrary URI, and does not offer call hierarchy or code-edit operations in this release. This borrows Serena's symbol-first usability and compact degradation, while keeping mutation ownership in Supercode's established tools.

#### Tool contract

`packages/core/src/tool/lsp.ts` owns both local Effect schemas. The direct tool has this deliberately small, non-RPC contract:

| Field | Rules |
|---|---|
| `operation` | Required literal: `symbols`, `find`, `definition`, `references`, `implementations`, `hover`, or `diagnostics`. |
| `path` | Required for every operation; relative to the active location or an absolute path already contained by its project. It anchors profile/root selection for workspace `find`. It is never an LSP URI. |
| `symbol` | Required for `definition`, `references`, `implementations`, and `hover` unless a position is supplied. It is an exact dot-separated `DocumentSymbol.name` ancestry such as `Class.method`; no fuzzy or server-specific selector syntax. A duplicate still requires a position. |
| `query` | Required and non-empty for `find`; it is passed only to the selected root's `workspace/symbol` request. |
| `line`, `character` | Optional paired positive integers, 1-based UTF-16 line/column positions as the existing TUI/old tool contract expects; converted once to the LSP's 0-based UTF-16 position. They are the precision fallback, not a second URI or raw range API. |
| `server` | Optional string naming an enabled profile ID. Required when more than one enabled profile matches the path; it selects one profile and never asks several servers then merges their answers. |

The schema enforces operation-specific combinations rather than silently ignoring fields: `symbols` and `diagnostics` take only `path`/optional `server`; `find` takes `path`, non-empty `query`, and optional `server`; navigation/hover operations take `path`, optional `server`, and exactly one of exact `symbol` or the paired `line`/`character` fallback.

`references` always requests `includeDeclaration: false`; agents call `definition` separately when they need it. `diagnostics` is file-scoped in this release, so it cannot accidentally dump a workspace-wide problem list.

The declared output is a compact local schema rather than raw LSP JSON: `status` (`ok`, `empty`, `ambiguous`, `unavailable`, `busy`, `timed_out`, or `over_budget`), selected `server`/workspace-relative `root` when known, bounded typed items, `omitted` count when applicable, and diagnostics `freshness` (`current` or `unknown`). Its text projection is the agent-facing form. Sort items by workspace-relative path, start line, start character, then name before applying the 50-item/12-KiB budget, so server ordering cannot change a result.

### Explicit bounds and lifecycle policy

The LSP pool is process-wide because location graphs can remain retained. A local location service holds clients keyed by profile fingerprint, canonical active worktree, canonical analysis root, and configuration generation; the global pool governs whether a new client may become live.

| Resource or transition | Initial policy |
|---|---|
| Live server processes | One process-wide live client. A request may evict only an idle least-recently-used client; it never kills an active request merely to admit another. |
| Memory | Reserve 1 GiB for the single LSP slot. This is admission bookkeeping, not a portable OS-enforced RSS ceiling. A second process never runs concurrently: a request may wait for an idle LRU client to finish eviction and release the slot, but returns busy while the current client is active/non-evictable. MVP adds no child-RSS sampler because the process interface does not promise a portable one. |
| Requests | Serialize requests per client, allow at most four queued requests, and reject further work as busy. |
| Deadlines | A direct tool call has one 10-second end-to-end deadline across pool admission, startup, synchronization, and RPC. The post-edit hook has one 2-second end-to-end ancillary deadline across the same phases. No inner phase may reset either budget. |
| Documents/cache | Keep at most 32 open documents, no more than 1 MiB of final text per synchronized receipt/document, and 16 MiB combined document text, receipts, symbols, and diagnostics per client; evict least-recently-used documents with `didClose`. A larger file returns/skips as over-budget rather than producing an oversized `didChange`. Never persist the cache. |
| Receipt staging | Keep at most 64 pending completed mutation receipts and 16 MiB of receipt text per location, plus 128 receipts and 32 MiB across all locations in `LspPool`; consume them by `sessionID` plus tool-call ID in `execute.after`, expire unconsumed entries after two minutes, and clear them on config/location close. If either budget is full, decline the new ancillary receipt rather than evicting an in-flight one. |
| RPC traffic | Reject/tear down a client for a malformed or over-4-MiB frame; retain only the last 64 KiB of stderr for an unavailable/crash explanation. |
| Idle | Send graceful shutdown and exit after two minutes with no request or diagnostic wait. Location/configuration shutdown closes immediately. |
| Crash/timeout | Invalidate all document/diagnostic state, release the slot, and start fresh on a later request. Send `$/cancelRequest` first on timeout; if it does not settle promptly, recycle the client. Apply a short bounded cooldown after repeated crashes. |
| Tool projection | Cap semantic output at 12 KiB and 50 locations/symbols. Degrade semantically to per-file counts or shallow symbol names and state how many items were omitted. |
| Post-edit diagnostics | Wait at most two seconds for matching target-file diagnostics and append at most 20 warning/error entries or 4 KiB, with an omitted count. A timeout means unknown/not-yet-published, never clean. |

For a planned idle close, send `shutdown` only if initialization completed, follow it with `exit`, close stdin, then use the existing stdio-process one-second graceful wait plus one-second terminate/kill escalation. A configuration/location close and a crash/timeout recycle skip graceful protocol work when the connection is stale or unsafe, terminate through the scoped child cleanup, and release the pool lease only after child cleanup.

The local profile resolver canonicalizes the active `Location.project.directory` worktree, starts at the canonical document parent, and never walks above that worktree. Python selects the nearest `pyrightconfig.json` or `pyproject.toml`, falling back to the active worktree root when neither exists. Rust selects the nearest `rust-project.json` when present; otherwise it finds the nearest `Cargo.toml`, then walks its ancestors through the active worktree to the nearest `Cargo.toml` whose `Bun.TOML.parse` result has a top-level `workspace` table, falling back to the original nearest manifest if none does; when there is no Rust marker at all, it falls back to the active worktree root. A malformed candidate is treated as not-a-workspace marker and does not abort analysis. It uses the chosen manifest directory as both LSP `rootUri` and child `cwd`. This gives Varco's Python project and nested Rust Cargo workspace distinct, correctly rooted clients while retaining the process-wide admission guard.

The global `LspPool` is a `makeGlobalNode` service. A location-scoped `Lsp` manager registers an idle-close callback with its lease; a pool admission either grants an unused slot, asks one idle least-recently-used lease to close and waits for release, or returns `busy`. It never owns a location's `Tool.Service` or executes a tool itself.

#### Client lifecycle and freshness state

```mermaid
stateDiagram-v2
  [*] --> absent
  absent --> starting: admitted request or diagnostic sync
  starting --> ready: initialize succeeds for current config generation
  starting --> absent: start fails / generation changes
  ready --> ready: serialized request or document sync
  ready --> idle: active request count reaches zero
  idle --> ready: next request before idle deadline
  idle --> stopping: idle eviction / 2-minute deadline
  ready --> stopping: config change / location close / unrecoverable timeout
  stopping --> absent: child exits and lease releases
```

- A client key is the profile fingerprint, canonical active-worktree directory, analysis root, and config generation. The location `Lsp` manager opens one child Effect `Scope` when it creates that retained client and owns it through idle/config/location close; request effects borrow it but never own its finalizer. The client has one shared startup deferred, one serialized request queue, active-request count, last-used timestamp, and a scope-owned child.
- A document entry is keyed by canonical file URI and holds content hash, monotonically increasing version, open/closed state, document-symbol cache, and diagnostic generation. Cache byte accounting includes both structured cached results and retained synchronized text.
- Request and post-edit diagnostic wait both increment active-request count. An idle timer starts only after the count returns to zero; an LRU eviction may close only an idle entry.
- Completion checks both client and document generations before publishing a cached response or appending diagnostics. A config reload, crash, timeout recycle, or newer content hash makes older responses unusable.

### Permission and path policy

The direct tool is available only when `Location.workspaceID` is absent. It resolves a lexical file target through `FileAccess`, then uses local `FSUtil.resolve` on the existing target and active `Location.project.directory` worktree before testing containment. A missing direct-tool target is rejected; it is never accepted as a lexical URI. The only missing-path exception is a `didClose` from a previously tracked, lock-time receipt. It does **not** call `authorizeExternal`: a lexical external path or an in-worktree symlink that resolves outside the active worktree is rejected. Only then does it call `Permission.Service.assert` for action `lsp`.

`lsp` is a worktree-root process-launch permission, not a per-file read permission: its single resource and save value are the canonical active-worktree root. Therefore `lsp: "*"` or a root-wide rule is meaningful; a rule such as `lsp: "src/**"` must not be documented as constraining a child process. The target path remains permission metadata for the existing TUI presentation. Supercode filters every URI returned by a server through the same active-worktree containment rule and converts accepted locations to worktree-relative references. Deleted paths are never newly canonicalized; a post-edit close may use only a previously tracked, already-validated document URI.

Automatic diagnostics cannot call blocking `assert` after a write: a prompt or decline must not turn an already-completed edit into an error. Add `Permission.Service.check(input: AssertInput): Effect<Permission.Effect, SessionErrors.NotFoundError>`, a narrow non-prompting operation that calls the existing configured-and-hook `evaluateInput` path but creates no pending request, publishes no permission event, and treats a closed service as `deny`. Preserve current Permission semantics exactly: configured `ask` and unmatched rules evaluate to `allow` unless a permission-evaluation hook changes the result; only configured deny short-circuits. The diagnostic hook proceeds only on returned `allow`, otherwise silently leaves the successful mutation unchanged. This Core-only method is not exposed through the public plugin host.

Do not add `lsp` to the agent permission path/home normalization set: it is intentionally root-wide and is not a path-granular filesystem action.

### Final-content diagnostics through a lock-time mutation receipt and `execute.after`

`execute.after` is too late to reread disk safely: a later mutation may have committed after the first tool leaf released its lock. While at least one local profile is enabled, install a private two-phase `FileMutation` receipt observer and `execute.after` hook; dispose both when the last profile is disabled. This avoids widening the generic plugin hook and ensures disabled LSP does not run an early-return callback for every mutation. While an edit/write/patch still holds its complete mutation lock, it first reserves physical document IDs for every existing source before overwrite/removal, then completes the bounded receipt after formatting. Each upsert has its final contained document ID, text/hash, and per-document revision; each deletion or move source retains its pre-removal document ID/revision. Patch supplies both sides of a move from its prepared hunks, so the receipt retains information the public patch output intentionally omits.

The internal LSP config plugin subscribes to receipts and registers its `execute.after` hook only while a local LSP profile is enabled. Its reserve phase may perform only local physical-path resolution under the existing lock to create IDs; completion is synchronous state insertion into the LSP manager. Neither phase starts a process nor sends LSP traffic under the mutation lock. With no subscriber/hook, disabled LSP adds no final-content read, hash, physical-path resolution, callback invocation, server work, or diagnostic wait.

The `execute.after` hook then looks up the completed call's receipt by session and tool-call ID rather than rereading disk or decoding generic unknown output. It gives the receipt one end-to-end two-second ancillary deadline beginning at hook entry, including queue admission, lazy startup, initialization, document synchronization, and diagnostic retrieval. The manager sends `didOpen`, monotonically-versioned full-text `didChange`, or `didClose` from the receipt, waits for matching diagnostics, and checks immediately before append that every receipt revision/hash and configuration generation is still current. If a later mutation or config reload superseded it, the earlier result receives no diagnostic text rather than diagnostics for newer disk content.

For each current target, diagnostics are keyed by client/document generation and version. The manager prefers pull diagnostics where advertised and otherwise awaits a new push notification. Versioned stale diagnostics are discarded; versionless delayed diagnostics are reported only as best-effort and never described as a clean result. The hook appends only bounded target-file warning/error details to the existing text content, preserving existing output and metadata. Expected server, capacity, permission, admission, startup, and timeout failures are contained inside the ancillary hook.

---

## Open Questions

### Resolved During Planning

- **In-repo builtin or public package?** Use an internal Core plugin plus private runtime service. This provides normal permission, local-process, and scoped-cleanup behavior without publishing powerful host capabilities.
- **Plugin options or top-level configuration?** Retain the current top-level `lsp` config and its migration/normalization behavior. It is already disabled by absence and requires fewer public surfaces than a new plugin-options contract.
- **Direct tool or Code Mode?** Use one direct `lsp` tool. It preserves the existing TUI input/display contract and lets the tool enforce concise semantic results rather than exposing raw RPC through a scripting surface.
- **Pyright and ty selection?** Make ty explicit; do not silently substitute it for Pyright or merge two Python servers' answers.
- **Automatic diagnostics with two matching profiles?** Skip the ancillary diagnostic rather than inventing a Pyright/ty priority; direct calls require `server` in that case.
- **Automatic binary acquisition?** Never install or download a language server. A missing configured executable is an explicit unavailable result.
- **Post-edit permissions?** Add a non-prompt policy check and run automatic diagnostics only when it returns `allow`; direct calls continue to use normal permission assertion.
- **Public events or generated client work?** Do not revive the stale LSP event or add an API. Tool results carry the needed feedback, so no Client generation is required.

### Deferred to Implementation

- **Exact cooldown duration:** keep the stated one-client admission policy and reservation constant; select a small bounded restart cooldown in the client implementation. Per-child RSS sampling/enforcement is explicitly deferred rather than implied by this budget.
- **Exact server initialization options:** begin with minimal capability negotiation and the configured initialization payload. Add a server-specific option only when the fake-server contract or Varco acceptance demonstrates it is necessary.
- **Custom servers:** add a new configuration contract that explicitly supplies `languageId`, profile/root rules, and fixture coverage before accepting arbitrary configured commands. Do not infer a language ID from an extension list.

---

## Output Structure

    packages/core/
      src/
        lsp/
          client.ts
          diagnostic.ts
          language.ts
          launch.ts
          pool.ts
          server.ts
          index.ts
        config/plugin/lsp.ts
      test/
        fixture/lsp/fake-lsp-server.cjs
        config/lsp.test.ts
        lsp.test.ts
        tool-lsp.test.ts

This is a scope map rather than a mandated layout. The former LSP module boundaries are useful starting points, but implementation may merge small files when that makes the current Effect code clearer.

---

## High-Level Technical Design

> *This illustrates the intended approach and is directional guidance for review, not implementation specification. The implementing agent should treat it as context, not code to reproduce.*

```mermaid
sequenceDiagram
  participant C as LSP configuration
  participant P as Internal LSP plugin
  participant T as Direct lsp tool
  participant M as Scoped LSP manager
  participant S as Local language server
  participant E as edit/write/patch
  participant R as FileMutation receipt

  C->>P: configuration update
  P->>M: reconcile profiles and generation
  P->>T: advertise or hide tool
  T->>M: authorized symbol request
  M->>S: lazy initialize and synchronize document
  S-->>M: semantic response or diagnostics
  M-->>T: bounded agent projection
  E->>R: reserve and complete under mutation lock
  E->>P: completed execute.after event
  P->>R: look up call receipt
  P->>M: serialize exact receipt reconciliation
  M->>S: didChange or didClose
  S-->>M: fresh diagnostics or timeout
  M-->>P: bounded append-only diagnostic result
```

---

## Implementation Units

### U1. Establish current LSP configuration, profiles, and bounded admission

**Goal:** Turn the existing dormant configuration into an explicitly opt-in, current LSP profile policy and provide the location/process lifecycle primitives before registering any agent tool.

**Requirements:** R1, R2, R5, R6, R10.

**Dependencies:** None.

**Files:**
- Create: `packages/core/src/lsp/index.ts`
- Create: `packages/core/src/lsp/language.ts`
- Create: `packages/core/src/lsp/pool.ts`
- Create: `packages/core/src/config/plugin/lsp.ts`
- Modify: `packages/core/src/instance.ts`
- Modify: `packages/core/src/plugin/internal.ts`
- Modify: `packages/core/test/config/config.test.ts`
- Create: `packages/core/test/config/lsp.test.ts`

**Approach:**
- Add `LspPool` as a `makeGlobalNode` and `Lsp` as a location node. `LspPool` owns capacity tickets, idle-LRU eviction decisions, reservation accounting, and final cleanup; `Lsp` owns local process creation through its `Environment`. Make `Lsp.node` depend on `LspPool.node`, `Environment.node`, `Location.node`, and `FSUtil.node`; add it to `Instance.graph`, add `Lsp.Service` to the captured internal-plugin services, and append the config plugin after `ConfigPolicyPlugin` in the post internal-plugin list. That keeps it after all edit/write/patch registrations and the existing lifecycle hook registration it observes.
- Build a compact current profile catalog for `pyright`, `ty`, and `rust`. Define the argv, language IDs, extension matching, and root-marker preference in this current module; do not import the V1 config runtime list.
- Preserve the current `ConfigLSP.Server` wire shape: every enabled object entry already carries a command. The Core resolver rejects empty command arrays and enabled unknown profiles as unsupported, logs one configuration warning per generation, and continues with any valid known profile in the same map; it merges configured `env` and `initialization` only after resolving one of the three known profiles. `lsp: true` is the only shorthand that uses the profile table's default argv.
- Use `ConfigEntryObserver` and `Config.latest` to derive the highest-priority `lsp` setting. Normalize the effective LSP value to a stable fingerprint and make unrelated/no-op config updates no-ops. When that fingerprint changes, the config plugin first disposes the current receipt observer/after-hook and clears staged receipts, then calls `lsp.configure(...)`, installs fresh registrations only if a local profile is now available, and finally calls `ctx.tool.reload()`. Invoke that same reconcile once after the observer closes its startup race and before registering the stable transform—`ConfigEntryObserver.observe` does not invoke its reload callback initially. Keep the returned registrations and dispose them before disabling the last local profile, replacing the configuration generation, or closing the plugin scope. The transform reads the manager's current availability. A captured older tool definition must still consult the current generation before work starts.
- Leave V1 decoding/migration code unchanged. Add compatibility coverage in the existing current-config migration tests to prove legacy LSP values still reach the current top-level `lsp` key.

**Patterns to follow:**
- `packages/core/src/config/plugin/formatter.ts` for configuration observation and built-in/default overlay behavior.
- `packages/core/src/mcp/shared.ts` and `packages/core/src/mcp/stdio.ts` for global coordination separated from location-scoped process execution.
- `packages/core/src/instance.ts` for explicit node dependencies and lifecycle ordering.

**Test scenarios:**
- **Happy path:** absent, `false`, and empty LSP configuration produce no available profiles; `true` produces only the `pyright` and `rust` defaults.
- **Happy path:** an object configuration is an allowlist; explicit profile argv/environment/initialization values and disabled entries resolve deterministically, while only `true` uses default argv.
- **Edge case:** ty and Pyright can both be configured but a Python request without a selected server is rejected as ambiguous rather than silently merging answers.
- **Error path:** an empty command and an enabled unknown profile produce an invalid/unsupported configuration; a missing binary produces an unavailable result; an unknown disabled entry is a valid no-op. None spawns a process.
- **Integration:** a config reload retires the old server generation, removes the tool when no profile remains, and cannot leave a retained location client consuming a global pool slot.
- **Disabled behavior:** absent, `false`, empty, and workspace-backed effective configurations leave no LSP `execute.after` hook or mutation-receipt observer registered; an edit therefore does not evaluate an LSP capture closure.
- **Integration:** two locations contend for the one process-wide ticket; only an idle client can be evicted, while an active client makes the second request fail as busy.
- **Placement:** a workspace-backed location advertises no LSP tool and cannot invoke its configured command; local worktree resolution uses `Location.project.directory`, never `Location.project.canonical`.
- **Compatibility:** historical V1 LSP configuration still migrates through the existing top-level key; current LSP code has no V1 runtime import.

Use the repository's `effect/testing` `TestClock` for idle-expiry, cooldown, and deadline logic; no test should sleep for the two-minute production idle duration.

**Verification:**
- Configuration alone does not start a language server.
- The profile/capacity policy has one authoritative current source and no longer treats the V1 list as live runtime behavior.
- Every acquired pool ticket is released on config replacement, location shutdown, client crash, and idle exit.

### U2. Port the bounded stdio client and document lifecycle from the former runtime

**Goal:** Rebuild the useful protocol layer from the old LSP client around current Effect location services, with correct document freshness, cancellation, and bounded resource handling.

**Requirements:** R2, R4, R5, R6, R7, R9, R10.

**Dependencies:** U1.

**Files:**
- Create: `packages/core/src/lsp/client.ts`
- Create: `packages/core/src/lsp/diagnostic.ts`
- Create: `packages/core/src/lsp/launch.ts`
- Create: `packages/core/src/lsp/server.ts`
- Create: `packages/core/test/fixture/lsp/fake-lsp-server.cjs`
- Create: `packages/core/test/lsp.test.ts`
- Modify: `packages/core/package.json`
- Modify: `bun.lock`

**Approach:**
- Port only the former protocol framing, initialize/capability negotiation, push/pull diagnostic handling, and server/profile decomposition. Use `vscode-jsonrpc` and `vscode-languageserver-types` as direct Core dependencies because the retired runtime used them for standard LSP structures. Build the small transport-agnostic `MessageReader`/`MessageWriter` adapter over the location `Environment` stdout stream and queued stdin; do **not** import the retired Node-bound `vscode-jsonrpc/node` stream transport or spawn through raw Node/Bun APIs.
- The adapter owns LSP's `Content-Length` boundary: buffer at most 8 KiB of ASCII headers, require exactly one case-insensitive positive decimal `Content-Length`, reject a declared body over 4 MiB before buffering it, read exactly that many bytes, then parse one JSON-RPC message. Its 64-entry ordered outgoing queue UTF-8 encodes the message, rejects a body over 4 MiB before writing, and emits `Content-Length: <bytes>\r\n\r\n<body>` as one queued frame. Parser/write error, stdout end, explicit close, or child exit closes the `vscode-jsonrpc` connection, fails pending work, ends queues, and remains scoped to the client child.
- Replace retired instance state, event bridge, raw process, and Promise orchestration with current Effect scopes, `Environment.Service.spawner`, `Environment.files`, and the U1 pool. When the location manager creates a retained client, it opens a child Effect scope and keeps that scope until idle eviction, configuration replacement, or location close. Child stdout/stderr streams, queued stdin, client timers, and shutdown belong to that manager-owned scope; a direct-tool request may cancel its own RPC but must not close the client scope that another request can reuse.
- Key a local client by configured server fingerprint, canonical active-worktree directory, analysis root, and configuration generation. Share an in-flight startup promise; caller interruption must not tear down a startup still needed by another request.
- Synchronize documents by canonical URI and content hash. Read disk before semantic calls, open a relevant document on first use, send full-text `didChange` with a monotonically increasing version on every changed/resynchronized file, and `didClose` on deletion/eviction. Cache only non-empty current document-symbol responses and current diagnostics, with bounded LRU eviction.
- Initialize with UTF-16 position encoding and `publishDiagnostics.versionSupport: true`; advertise workspace configuration/folders and pull-diagnostic support. Send `initialized`, then `workspace/didChangeConfiguration` only when the profile has configured initialization settings. Respect static and dynamic pull-diagnostic registration; a push diagnostic without the matching supported version remains best-effort rather than evidence of freshness.
- Serialize requests per client. On timeout or interruption, send LSP cancellation, wait briefly, then recycle the client if it remains unsafe; return an explicit timed-out/restarted condition instead of an empty collection.
- Register only the narrow client-side requests needed by the selected profiles: `workspace/configuration`, `workspace/workspaceFolders`, `window/workDoneProgress/create`, diagnostics registration/refresh, and an explicit `workspace/applyEdit` rejection. The last one guarantees an LSP server cannot turn a navigation or diagnostic request into a workspace mutation.
- Normalize protocol response unions at this boundary: `DocumentSymbol[]` and `SymbolInformation[]`; `Location`, `Location[]`, and `LocationLink[]`; legacy/current workspace-symbol forms; and all hover markup variants. The tool layer receives only normalized internal symbols, locations, hover text, and diagnostics—never provider-specific wire unions.
- Validate all inbound/outbound URI and frame boundaries. The local service never returns or follows a location outside the canonical active worktree.

**Fake-server contract:**
- The fixture is a dependency-free CommonJS child launched with `process.execPath`, speaks actual `Content-Length` framed JSON-RPC over stdio, and records received messages to a file supplied in argv. It must not import a real language server or the Core client under test.
- Its normal profile advertises document symbols, workspace symbols, definition, references, implementation, hover, push diagnostics, and pull diagnostics. It returns deterministic `DocumentSymbol`, `LocationLink`, and hover-markup variants, including one outside-root location so response normalization and filtering are testable.
- `initialize.initializationOptions.mode` selects fixture behavior: capability absent, delayed/stale diagnostics, hang-until-cancel, malformed/oversized frame, and exit-after-initialize. The record proves `initialize` root/workspace data, `initialized`, document version order, cancellation, `shutdown`, and `exit` without testing implementation internals.
- In normal mode, the fixture publishes a target-file type error with the matching `didChange` version and its `textDocument/diagnostic` handler returns the same current-content error only after observing that version; its record ties the pull report to the received document version. This makes the pull-preferred post-edit path testable. A special versionless delayed mode proves the hook never reports stale output as clean.

**Execution note:** Start with the fake stdio server and lifecycle tests before wiring the client into the agent tool. This is an integration boundary where mocks would miss framing, child cleanup, and version ordering.

**Patterns to follow:**
- Former files at `44b6938b2^:packages/opencode/src/lsp/client.ts`, `diagnostic.ts`, `language.ts`, `launch.ts`, and `server.ts` for protocol concepts only.
- `packages/core/src/mcp/stdio.ts` for scoped child-process cleanup, bounded stderr, and frame/error handling.
- `packages/core/test/fixture/mcp*.ts` for real child-process fixtures in CI.

**Test scenarios:**
- **Happy path:** the fake server receives the expected root URI, workspace folder, initialization payload, `initialized`, `didOpen`, and monotonic `didChange` versions; it supplies symbol, definition, references, implementation, hover, and diagnostics responses.
- **Happy path:** a Python path resolves to the nearest Python manifest root. A Rust path in a Varco-shaped `rust/crates/example/src/lib.rs` fixture resolves to `rust/Cargo.toml` when that ancestor declares `[workspace]`, rather than the nearest crate `Cargo.toml`; both roots and cwd remain bounded by the active worktree.
- **Fallback:** Python and Rust files with no configured root marker use the canonical active worktree as both `rootUri` and child cwd; they never walk above it looking for a parent-project marker.
- **Cache:** unchanged content avoids a second document-symbol request; changed content and a server/config generation change invalidate the cached answer; empty/unready symbol results are not cached.
- **Error path:** missing/duplicate/non-decimal/oversized `Content-Length`, malformed JSON body, unsupported capabilities, missing executable, process exit, oversized outbound frame, and a stalled request produce explicit unavailable/error outcomes and leave no child, queue, or timer after scope cleanup.
- **Concurrency:** concurrent requests for the same key share exactly one startup; per-client requests serialize; an interrupted or timed-out request sends cancellation and cannot block the next request behind stale state or close the manager-owned child/process that a later request reuses.
- **Security:** on a local placement, `..`, symlink escape, encoded external file URI, and external locations returned by the fake server are rejected or filtered before document access/output; a workspace-backed placement never advertises or starts LSP.
- **Diagnostics:** normal mode's post-edit result consumes the fixture's matching pull report; push diagnostics with a matching version are retained; stale versioned diagnostics are discarded; pull diagnostics are used only when advertised; a timeout is represented as unknown rather than no errors.

**Verification:**
- The Core package can exercise every protocol path against the fixture without a real language-server binary.
- Client shutdown drains or terminates every spawned process and releases its pool ticket.
- No response can cause an agent-visible file reference outside the active project.

### U3. Register the direct semantic tool and enforce LSP authorization

**Goal:** Make the bounded manager available to agents only through one direct, Serena-inspired tool with normal Supercode permissions and an input shape compatible with the existing TUI.

**Requirements:** R1, R2, R3, R4, R6, R7, R9, R10.

**Dependencies:** U1, U2.

**Files:**
- Modify: `packages/core/src/config/plugin/lsp.ts`
- Create: `packages/core/src/tool/lsp.ts`
- Modify: `packages/core/src/permission.ts`
- Create: `packages/core/test/tool-lsp.test.ts`
- Modify: `packages/core/test/permission.test.ts`
- Modify: `packages/core/test/lib/permission.ts`
- Modify: `packages/tui/test/util/permission.test.ts`

**Approach:**
- In the internal config plugin, register one stable `ctx.tool.transform`. It adds `lsp` only while a current profile is available, sets `codemode: false`, preserves `operation`/`path`/`line`/`character`, and delegates the typed semantic work to the LSP service. It must not expose a generic method name, arbitrary URI, or raw JSON-RPC payload.
- Resolve symbol selectors through the document-symbol cache first. A selector is exact dotted symbol ancestry; use explicit 1-based line/character only as a precision fallback, require an explicit non-empty workspace query, and return an ambiguity result when selection cannot be made safely.
- Render operations into compact, deterministic text before generic tool-output processing: project-relative locations, symbol name/kind/range, a shallow overview, or bounded hover/diagnostics. Apply per-operation item and byte limits before constructing the result; progressively summarize instead of raw-string truncating.
- Use normal `Permission.assert` for direct calls after `FileAccess` lexical resolution, canonical containment, and before any document read, server spawn, or server-root initialization. Reject rather than approve external/symlink-escaped paths. Include selected profile and operation metadata in the existing permission request while retaining the TUI's recognized fields.
- Add `Permission.Service.check` for the later diagnostics hook. It returns the same `allow`/`ask`/`deny` policy outcome as the existing rule and permission-hook evaluation, but creates no request and grants no authority. Do not add that capability to the public plugin host.
- Keep `lsp` out of agent path expansion: the permission resource is the canonical active-worktree root, not the single requested file. Document and test that a root-wide allow controls launch while a `src/**` rule does not masquerade as a child-process sandbox.
- Retain the existing TUI implementation because the input shape matches it. Add regression coverage rather than adding a panel or changing tool-display behavior.

**Patterns to follow:**
- `packages/core/src/tool/mcp.ts` for one stable transform refreshed as backing availability changes, without adopting MCP transport or naming.
- `packages/core/src/tool/plugin/read.ts` and `packages/core/src/tool/AGENTS.md` for a leaf that owns path resolution and permission order.
- `packages/tui/src/util/tool-display.ts` and `packages/tui/src/util/permission.ts` for the retained display contract.

**Test scenarios:**
- **Happy path:** enabled configuration advertises one direct `lsp` tool; disabled/empty/reloaded-off configuration does not advertise it and a captured old executor cannot start a server.
- **Happy path:** `symbols`, `find`, definition, references, implementations, hover, and diagnostics select the fixture's expected capability and return workspace-relative `file:line:column` results.
- **Edge case:** nested symbols, duplicate names, Unicode positions, an empty hover, a no-match workspace query, an absent capability, an incompatible explicitly selected profile, and two configured Python profiles return distinct, explainable outcomes without spawning an unrelated server.
- **Bounds:** an oversized reference/symbol/hover response stays below the tool budget, preserves a useful summary, and identifies omitted results; zero references are described as a server answer, not proof that deletion is safe.
- **Permission and path:** deny hides or rejects the tool as appropriate and starts no child; direct allow follows the canonical source/resource flow; `ask` behavior can request normal approval for a direct call. A missing direct-tool path is rejected before resolution/spawn, while only an already-validated receipt may close a deleted document.
- **Permission integration:** the new non-prompt check preserves current allow/unmatched/configured-ask behavior, reports hook-forced ask and deny without creating a pending permission request or permission event, and returns deny after close; a root-wide LSP rule controls process launch and a path-narrow LSP rule does not falsely authorize it.
- **TUI compatibility:** the existing permission renderer continues to show operation, file path, and position for the new tool input.

**Verification:**
- The agent receives semantic, bounded navigation rather than a raw language-server control surface.
- A direct LSP request cannot read, root a server in, or reveal a location outside the current project.
- No Core Server/Protocol/Client generation work is introduced.

### U4. Append finalized post-mutation diagnostics and retire obsolete TODOs

**Goal:** Use the plugin's `execute.after` hook to make type feedback immediate after successful edits while preserving core mutation outcomes and existing formatter behavior.

**Requirements:** R5, R7, R8, R9, R10.

**Dependencies:** U2, U3.

**Files:**
- Modify: `packages/core/src/config/plugin/lsp.ts`
- Modify: `packages/core/src/tool/plugin/edit.ts`
- Modify: `packages/core/src/tool/plugin/write.ts`
- Modify: `packages/core/src/tool/plugin/patch.ts`
- Modify: `packages/core/src/file-mutation.ts`
- Modify: `packages/core/test/file-mutation.test.ts`
- Modify: `packages/core/test/tool-edit.test.ts`
- Modify: `packages/core/test/tool-write.test.ts`
- Modify: `packages/core/test/tool-patch.test.ts`
- Modify: `packages/core/test/tool-lsp.test.ts`

**Approach:**
- Add a private two-phase `FileMutation` receipt-observer API, not a public Plugin API: `beginReceipt` receives session/tool-call identity plus pre-mutation source/destination facts while they still exist, and returns an optional writer; `writer.complete` accepts final upsert text/hash (or an over-budget marker) and deletion/move facts after formatting. The LSP observer resolves each existing local source/destination to a physical document ID within the active worktree during `beginReceipt`, then stores the completed receipt/current revision/configuration generation synchronously. It never starts a server or sends LSP traffic under the mutation lock.
- Make `edit`, `write`, and `patch` begin their receipt before their first overwrite/remove and complete it after formatter completion but before releasing their complete mutation lock. Add an outer `fileMutation.withLock(...)` around write's existing read/permission/write/format flow, matching edit's complete transaction lock and using the active `Location` directory for its lock key; place receipt reserve/complete inside that new lock. Patch begins with add/update/delete/move-source and move-destination prepared-hunk facts, so it retains canonical move source/destination IDs without a second parse or public output-schema expansion. Keep both phases lazy so LSP disabled/no-listener paths do not resolve paths, hash, or reread content.
- Dynamically register `ctx.tool.hook("execute.after")` when the first local profile becomes available, retaining its `Registration`; dispose it when the last profile disappears. For completed `edit`, `write`, and `patch`, the hook locates the receipt by session and hook call ID; it does not cast/decode generic hook input/output or change `ToolHooks`. A missing receipt is a no-op.
- Tie both observer and after-hook to LSP configuration lifetime: subscribe/register only after a local profile becomes available; dispose and clear staged receipts before disabling/replacing that configuration generation or closing the location. Bound unconsumed receipt staging and expire it as defined in the resource table.
- Reconcile the receipt through the manager's per-document coordinator. For existing files use the captured final text and completed physical document ID, never a late disk reread; for a deleted or move-source path, use its pre-removal contained document ID for `didClose`. If physical resolution shows an escape or no valid source ID exists, drop that receipt item. Do not synchronize directly from the patch tool's early edited event. On a failed or partial patch, discard the incomplete receipt and append nothing.
- Use the new non-prompt permission decision before ancillary collection. If it is not already allowed, if no enabled profile matches, if more than one profile matches (for example both `pyright` and `ty`), or if the client cannot start, leave the completed mutation untouched. Automatic diagnostics never choose between matching Python profiles; a direct request must name `server` instead.
- Start one two-second ancillary deadline at hook entry and pass only remaining time through admission, lazy startup, initialization, synchronization, and matching push/pull diagnostics. Correlate by document generation/version where supplied, then recheck the receipt's revision/hash immediately before appending. If it is no longer current, suppress the append. Otherwise retain only the final target-file warning/error set, cap the rendered entries/bytes, and append text content without discarding the original tool output, machine output, or metadata. A fresh empty set, timeout, superseded receipt, or versionless delayed set adds no "clean" claim; only warning/error feedback is appended.
- Remove only the LSP-specific TODO comments in edit, write, and file-mutation once the hook has the real coverage. Keep unrelated snapshot, watcher, transaction, and crash-recovery TODOs intact.

**Patterns to follow:**
- `packages/plugin/src/effect/tool.ts` for the completed/error hook union and mutable result boundary.
- `packages/core/src/tool/plugin/patch.ts` for typed patch output and the formatter ordering that the hook must respect.
- Existing edit/write/patch tests for exercising the actual tool registry and mutation path rather than a copied helper.

**Test scenarios:**
- **Happy path:** a successful edit, write, and multi-file patch make the fixture see the lock-time finalized post-formatter text and a monotonic document version; a fixture type error appears in the returned mutation result with compact file/line/severity text.
- **Happy path:** add, delete, and move patch operations result in the correct open/change/close lifecycle and do not leave stale diagnostics for a removed source file.
- **Receipt boundary:** a receipt observer sees a delete/move source's contained physical document ID before removal and its destination's final post-formatter text/hash before lock release; with no observer, neither lazy receipt phase evaluates. Receipts are keyed by session/call, cleared across config/location close, and bounded/expired when no after-hook consumes them; location or process-wide staging exhaustion skips the new ancillary receipt without evicting another call.
- **Concurrency:** force a second same-file mutation to commit after the first leaf releases its lock but before the first after-hook waits. The first receipt is marked superseded and appends nothing; only a matching current receipt may append diagnostics. Independent files reconcile independently within the queue limit.
- **Error path:** a stalled pool admission, spawn, initialize, diagnostic request, crash, unavailable capability, denied or hook-forced-ask automatic permission, missing server, ambiguous automatic Python profile selection, and versionless late diagnostics all honor the single two-second end-to-end ancillary deadline, leave the original completed result successful, and do not append a false clean state.
- **Partial failure:** a patch that writes some files then fails captures no receipt and does not append a diagnostic; a subsequent direct LSP request resynchronizes actual file content rather than trusting stale cache.
- **Bounds:** a source file over the 1-MiB synchronization limit produces no post-edit LSP work; large diagnostic sets append no more than 20 target-file warning/error entries or 4 KiB and state that additional diagnostics were omitted.
- **Regression:** the only removed TODOs are the three LSP notification/diagnostic placeholders; formatter and mutation test expectations remain intact.

**Verification:**
- A successful type-invalid edit gives the agent a prompt, bounded diagnostic without a second tool call.
- Ancillary LSP behavior can never convert a successful edit/write/patch into an error or delay it beyond the two-second end-to-end ancillary deadline.
- The old core TODOs are obsolete because the plugin hook, not a new mutation-specific LSP call site, owns the behavior.

---

## System-Wide Impact

- **Interaction graph:** effective `lsp` config → internal config plugin → location LSP manager plus process-wide pool → direct tool or post-mutation hook → local stdio server. The TUI continues to render the direct tool and permission prompt through its existing input shape.
- **Error propagation:** direct calls surface permission, capability, binary, capacity, crash, and timeout errors explicitly. Post-mutation diagnostics convert all expected LSP failures into an unchanged successful mutation result.
- **State lifecycle risks:** configuration generations, client generations, document versions, diagnostics, and tool-call completion are separate. A stale server response, delayed diagnostic, config reload, or crash must not cross one of those boundaries.
- **API surface parity:** there is no Server/Protocol/Client contract change and no generated client work. The only deliberate Core service additions are a non-prompt internal permission policy check and a private lock-time `FileMutation` receipt observer; neither is exposed to third-party plugins.
- **Integration coverage:** real fake-server child-process tests prove framing, cancellation, root resolution, scope cleanup, final-content mutation sync, permissions, and output bounds that unit-only mocks would miss.
- **Unchanged invariants:** `Tool.Service` stays location-scoped; generic plugin visibility remains separate from authorization; core edit/write/patch retain ownership of mutation/formatting; existing TUI LSP renderer remains a direct-tool renderer, not an LSP status view.

---

## Risks & Dependencies

| Risk | Mitigation |
|---|---|
| A language server returns different capabilities or diagnostics behavior from another profile | Negotiate capabilities, use small profile adapters, test generic unsupported outcomes, and do not claim uniform behavior. |
| Pyright and rust-analyzer consume large memory in a retained location graph | Use one process-wide live-server slot, bounded documents/frames/queues, idle shutdown, and an honest 1-GiB admission reservation rather than a false hard RSS claim. |
| A timed-out request leaves a server serialized or corrupt | Send cancellation, recycle the client when needed, invalidate state, and return an explicit timeout rather than an empty answer. |
| A post-edit hook races formatting or a later edit | Capture physical IDs and final formatted content under the mutation lock, serialize by document/revision, suppress superseded receipts, and discard incomplete failed mutations. |
| A server returns paths outside the active worktree or follows a symlink escape | On a local placement, canonicalize before read/root/spawn and filter every returned URI/location by the canonical active worktree; do not advertise LSP on a workspace placement. |
| Project-local config can name an executable | Treat this as the existing trusted-local configuration boundary, require explicit opt-in and argv, use no shell/installer, and defer a separate provenance/trust model. |
| Historic LSP code pulls in retired APIs or old broad behavior | Port only framing/profile concepts; rebuild orchestration against current Environment, config observer, scope, permission, and plugin APIs. |

---

## Operational / Rollout Notes

- Enablement remains explicit in Supercode configuration. The manual acceptance setup selects either the `pyright` profile (including an explicit BasedPyright-compatible argv) or `ty` for Python and the `rust` profile (rust-analyzer executable) for Rust; it does not rely on a package manager invoked by Supercode.
- CI uses only the fake LSP child process. Real-server validation is an opt-in local acceptance step, not a required CI dependency.
- **Varco preflight is explicit:** a fresh Varco checkout declares BasedPyright, not the stock `pyright-langserver`, and `rust-toolchain.toml` does not provision rust-analyzer. From the Varco root, first verify `./.venv/bin/basedpyright --version` and `rust-analyzer --version`. Configure the checked-in `.venv` server explicitly as shown above, make rust-analyzer available independently on `PATH`, and approve the normal root-wide `lsp` permission when the first direct request prompts. Supercode neither installs, downloads, nor falls back between Pyright, BasedPyright, ty, or rust-analyzer. If a command is absent, acceptance records the expected `unavailable` result rather than a pass.
- In the supplied Varco checkout, run these exact manual acceptance probes before declaring the feature ready. All returned locations must be worktree-relative and no excluded/generated target may be used.
  1. With `server: "pyright"`, call `symbols` for `varco/proxy/config_resolvers/settings_store.py`. The compact hierarchy includes top-level `ConfigOwnedKeyError`, `config_ownership_message`, and `SettingsStore`, with its methods nested under `SettingsStore`.
  2. With `server: "pyright"`, call `definition` at `varco/tests/test_provider_config.py:77:23` on `translate_provider_models`; it resolves to `varco/proxy/config_resolvers/provider_models.py:297`. Call `references` at `varco/proxy/config_resolvers/provider_models.py:297:5`; it includes the test reference and known workspace use sites such as `varco/proxy/read_model_list.py:27` and `:31`.
  3. Create the untracked temporary file `varco/_supercode_lsp_acceptance.py` through the `write` tool with `value: int = "not an int"`. Its successful write result includes a target-file BasedPyright diagnostic. Restore the checkout by deleting that file through the existing patch tool, then request diagnostics for an existing Python project file; it must not surface the deleted file's previous error as a current result. Never commit the temporary file.
  4. After the Python request is idle, with `server: "rust"`, call `symbols` for `rust/crates/host-python/src/adapter.rs`; it includes `missing_state`, `LifecycleStep`, `LifecycleEvent`, `PythonLifecycle`, `InvokeError`, and `RouteHost`. Then call `definition` at `rust/crates/python-bridge/src/routes/messages/host.rs:130:6` on `RouteHost`; it resolves to `rust/crates/host-python/src/adapter.rs:105`. A `references` request at `rust/crates/host-python/src/adapter.rs:105:11` includes the bridge implementation at `host.rs:130` and other workspace uses.
  5. Confirm the Rust tool result reports `rust/` as its root because `rust/Cargo.toml` is the nearest ancestor workspace manifest (the integration fixture separately proves child cwd equals that root), and that it admits only after the idle Python client is evicted or closed. Finally, wait for idle shutdown or close the Supercode location and verify no language-server child remains.
- After removing the temporary Python file, run the Varco project checks from its root: `./.venv/bin/basedpyright`, `./.venv/bin/pytest varco/tests -v`, and `cd rust && cargo fmt --check && cargo clippy --workspace && cargo test --workspace`.
- Do not run `bun run generate`: this plan deliberately keeps the existing `ConfigLSP` wire schema intact and changes no public Protocol, Server `HttpApi`, or generated Client contract.

### Verification commands

During implementation, run the focused tests from `packages/core`, for example:

```sh
bun test test/config/lsp.test.ts test/lsp.test.ts test/tool-lsp.test.ts test/file-mutation.test.ts
bun typecheck
```

After the focused suite and the manual pre-provisioned Varco acceptance pass, run `bun run check` from the repository root. Do not run tests from the repository root.

---

## Sources & References

- Current plugin API: `packages/plugin/src/effect/README.md`, `packages/plugin/src/effect/tool.ts`, and `packages/plugin/src/effect/PLAN.md`.
- Current internal plugin wiring: `packages/core/src/plugin/internal.ts` and `packages/core/src/config/plugin/formatter.ts`.
- Current process/tool patterns: `packages/core/src/mcp/stdio.ts`, `packages/core/src/tool.ts`, and `packages/core/src/tool/AGENTS.md`.
- Existing LSP compatibility seams: `packages/schema/src/config/lsp.ts`, `packages/core/src/v1/config/lsp.ts`, `packages/core/src/config/normalize.ts`, `packages/core/src/v1/config/migrate.ts`, `packages/tui/src/util/tool-display.ts`, and `packages/tui/src/util/permission.ts`.
- Historical implementation and fixtures: `44b6938b2^:packages/opencode/src/lsp/`, `packages/opencode/src/tool/lsp.ts`, and `packages/opencode/test/lsp/`.
- Serena source study and confidence review: links in Context & Research above.
- Varco manual acceptance targets: `~/repos/varco/pyrightconfig.json`, `varco/tests/test_provider_config.py`, `varco/proxy/config_resolvers/{provider_models,settings_store}.py`, `rust/Cargo.toml`, and `rust/crates/{python-bridge/src/routes/messages/host,host-python/src/adapter}.rs`.
