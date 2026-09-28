---
title: Settings Page and Supercode Themes - Plan
type: feat
date: 2026-09-28
topic: settings-page-and-themes
artifact_contract: ce-unified-plan/v1
artifact_readiness: implementation-ready
product_contract_source: ce-brainstorm
execution: code
---

# Settings Page and Supercode Themes - Plan

## Goal Capsule

- **Objective:** Replace the `/settings` modal with a full-screen, tabbed settings page modeled on oh-my-pi (OMP), make every setting supercode needs editable there — including declaring custom providers — and replace the 33 bundled themes with a supercode dark/light pair derived from superaligned.to.
- **Product authority:** the repository owner (single user of this fork). The Product Contract below is authoritative for behavior; the Planning Contract is authoritative for approach.
- **Open blockers:** none. Unasked details are recorded under Dependencies / Assumptions and Planning Contract › Assumptions.
- **Stop conditions:** stop and ask if a unit would write an API key into any config file, remove a user's custom theme file, or change the server config write endpoint's path.
- **Execution profile:** Deep; 10 units, server/schema first, then themes, then the page shell, then tabs. Each unit lands as its own commit with tests.
- **Product Contract preservation:** changed: Problem Frame setting count 33 → 35 (factual correction from the code). "Credential store" means supercode's existing local credential database, not the OS keychain.

## Product Contract

### Summary

A full-screen settings page with OMP-style tabs, a section rail, global search and immediate apply.
It edits TUI settings and global server settings, including a wizard that adds or edits OpenAI Chat, OpenAI Responses or Anthropic Messages compatible providers.
The theme set shrinks to supercode dark and supercode light, plus any user theme files.

### Problem Frame

Today `/settings` is a flat modal list of 35 TUI-only settings (`packages/tui/src/component/dialog-config.tsx`).
Server settings — default model, model tiers, permission mode, goal, workflows, hooks, MCP servers — have no UI, and the server's config write endpoint accepts only `shell`.
Declaring a custom OpenAI-compatible provider requires hand-editing `supercode.json`; the connect dialog only attaches credentials to integrations the server already knows.
The 33 inherited themes are upstream's identity, not supercode's.

### Key Decisions

- **OMP layout (sketch A).** Tabs across the top; tabs with two or more groups get a left rail to jump between groups; every setting is a row. Chosen over a three-pane control panel, a search-only list and per-feature sub-pages.
- **Immediate apply.** Changing a row writes it at once; there is no save step. The provider wizard is the exception and commits on its final step.
- **Global scope only, overrides surfaced.** The page writes the global layer. A row whose effective value comes from the project config shows an "overridden by project" badge with that value.
- **Custom providers: global config + credential store.** Provider definitions go to the global `supercode.json`; API keys go to supercode's credential store and never into a config file.
- **Wizard for adding and editing providers.** Adding runs a step-by-step wizard; Enter on an existing custom provider re-runs it prefilled.
- **Three API schemas.** The wizard offers exactly the protocols supercode already implements: OpenAI Chat Completions, OpenAI Responses and Anthropic Messages compatible.
- **Signature theme pair.** Built-in themes are supercode dark and supercode light only, colored from superaligned.to. The active theme is a plain setting — no terminal or OS detection. User theme files keep loading.

### Requirements

**Page shell**

- R1. `/settings` (and its keybind) opens a full-screen page that replaces the current modal; Esc closes it.
- R2. Tabs: General, Appearance, Models, Providers, Agent, Workflows, Hooks, MCP, Keys; ←/→ switch tabs.
- R3. A tab with two or more groups shows a left rail of group names; Tab jumps between groups.
- R4. Each row shows label and current value; rows that differ from the default carry a changed marker.
- R5. The selected row's description renders under the list and notes when an environment variable overrides it.
- R6. Typing searches settings across all tabs; results group by tab and choosing one jumps to that row in its tab.
- R7. Booleans and small enums change in place with Enter/Space; larger choices open a sub-list; text fields edit inline, and clearing one unsets it.
- R8. Rows overridden by the project config show a badge with the effective value (AE1).

**Settings coverage**

- R9. Every setting in today's modal is reachable in the new page.
- R10. Models tab: default model and the fast/standard/strong tiers, picked from available models.
- R11. Agent tab: default permission mode (ask/auto), goal auto-continue and auto-complete, compaction settings and subagent depth.
- R12. Workflows tab: verify commands (add, edit, remove, reorder), max parallel tasks and max tasks per run.
- R13. Hooks tab: list hooks per event and add, edit or remove a hook's command, matcher and timeout.
- R14. MCP tab: list servers with status and scope; add, edit, remove, enable/disable and restart a server.
- R15. Keys tab: list keybindings by group and rebind one (assumption; see Dependencies / Assumptions).

**Providers**

- R16. Providers tab lists custom providers (URL, schema, model count, status) and known integrations with their connection state; connecting a known integration keeps today's credential flow.
- R17. "Add custom provider" runs a wizard: API schema → base URL → API key (optional) → connection test with discovered models → name → save.
- R18. The schema step names typical servers for each option (e.g. vLLM, llama.cpp, LM Studio, Ollama, LiteLLM for Chat Completions).
- R19. The test step lists discovered models to include or exclude and prompts for context and output limits a server does not report.
- R20. A failed test shows the server's error and still allows saving with a warning (AE2).
- R21. Enter on a custom provider re-runs the wizard prefilled; the provider can also be disabled or removed.
- R22. The API key is stored in the credential store; the saved config never contains it (AE3).
- R23. A saved provider's models appear in the model picker without restarting supercode.

**Themes**

- R24. The 33 inherited built-in themes are removed.
- R25. supercode dark and supercode light ship as the only built-ins, derived from the superaligned.to palette below and covering every theme token the TUI uses.
- R26. The theme is chosen by a setting (supercode dark, supercode light or a user theme); there is no automatic light/dark detection.
- R27. User theme files in `themes/*.json` still load and appear in the picker.
- R28. Browsing themes previews each one live; Esc restores the previous theme (AE4).

### Palette

Light is taken from superaligned.to; dark is derived from the site's "ink" colorway. Rows marked derived are design choices, not site values.

| Slot | Dark | Light |
|---|---|---|
| background | `#0B0C0E` | `#FAFAF8` |
| surface | `#141518` (derived) | `#F4F4F5` |
| surface elevated | `#1C1E22` (derived) | `#FFFFFF` |
| border | `#2A2C31` (derived) | `#E4E4E7` |
| text | `#FAFAF8` | `#18181B` |
| text muted | `#A1A1AA` | `#71717A` |
| accent | `#3D5AFE` | `#3D5AFE` |
| selection | `#1E2A66` (derived) | `#E4E8FF` |
| success | `#2FBE7C` (derived) | `#1F8A5B` |
| warning | `#C98A2E` (derived) | `#8A5A16` |
| error | `#E5605A` (derived) | `#D14343` |
| info | `#93A5FF` | `#93A5FF` |

### Wireframes

Page shell (layout A):

```
╭─ Settings ─────────────────────────────────────────────────────────────╮
│ General  Appearance  Models  [Providers]  Agent  Workflows  Hooks  MCP  Keys │
├────────────────────────────────────────────────────────────────────────┤
│ ▸ Custom      │ ▸ localai    http://127.0.0.1:8080/v1   openai-chat  12 │
│   Connected   │   gateway    https://llm.example/v1     openai-resp   4 │
│               │   + Add custom provider…                               │
│               │                                                        │
│               │ OpenAI-compatible server on localhost. Enter to edit.  │
├────────────────────────────────────────────────────────────────────────┤
│ enter edit · ↑↓ move · tab section · ←→ tabs · type to search · esc    │
╰────────────────────────────────────────────────────────────────────────╯
```

Wizard, schema and test steps:

```
╭─ Settings › Providers › New (1/5) ──────╮  ╭─ Settings › Providers › New (4/5) ──────╮
│ Which API does the server speak?        │  │ Testing http://127.0.0.1:8080/v1 …       │
│ ▸ OpenAI Chat Completions               │  │ ✓ reachable · 12 models                  │
│   vLLM, llama.cpp, LM Studio, LiteLLM   │  │ ▸ [x] qwen3-coder  ctx 128k             │
│   OpenAI Responses                      │  │   [x] llama-4      ctx  —  ← set limit  │
│   Anthropic Messages                    │  │   [ ] embed-small                       │
│ enter next · esc cancel                 │  │ space toggle · e limits · enter next    │
╰─────────────────────────────────────────╯  ╰─────────────────────────────────────────╯
```

### Key Flows

- F1. Add a custom provider.
  **Trigger:** Providers tab → "Add custom provider".
  **Steps:** pick schema → enter base URL → enter key or skip → test, choose models, fill missing limits → name it → save.
  **Outcome:** the provider is in the global config, its key is in the credential store, and its models are selectable at once.
  Esc goes back one step; Esc on the first step cancels without writing anything.
  **Covers R17-R23.**
- F2. Change the theme.
  **Trigger:** Appearance tab → Theme.
  **Steps:** move through the list, and each highlighted theme applies live; Enter keeps it and Esc restores the previous theme.
  **Covers R26-R28.**

### Acceptance Examples

- AE1. **Covers R8.** Global default mode is `ask` and the project config sets `auto`: the Default mode row shows `ask` with the badge "overridden by project → auto".
- AE2. **Covers R20.** The test step gets a connection refused: the step shows the error and offers "save anyway"; saving adds the provider with a warning marker on its row.
- AE3. **Covers R22.** After adding a provider with a key, neither the global nor the project `supercode.json` contains the key.
- AE4. **Covers R28.** Theme is supercode dark; the user highlights supercode light, then presses Esc: the page is dark again and the setting is unchanged.

### Scope Boundaries

- Editing the project config layer from the page (it stays file-only; rows only show the override).
- Automatic dark/light switching from the terminal or OS.
- Auto-detecting a server's API schema from its URL.
- API schemas beyond the three supercode implements.
- OMP extras with no supercode counterpart (status-line presets, memory tabs, plugin marketplace).

### Dependencies / Assumptions

- The server config write path accepts only `shell` today; every server-side row depends on it accepting the settings above.
- Settings written to the global config reach running sessions without a restart, as model and provider changes do today through config reload.
- Keybinding editing (R15) was not discussed; it is assumed in scope because the Keys tab was in the chosen sketch.
- Saving a provider whose test failed is allowed (R20); this was not discussed.
- Permission rule editing is not in the Agent tab; only the default mode is. Rules stay file-only.

### Sources / Research

- oh-my-pi settings UI: https://github.com/can1357/oh-my-pi (`packages/tui/src/overlays/settings-selector.ts`, `settings-defs.ts`, `components/settings-list.ts`, `docs/settings.md`, `docs/theme.md`, `docs/models.md`). Custom providers there are file-only (`models.yml`); there is no in-TUI add flow to copy.
- Upstream pi-mono settings list: https://github.com/badlogic/pi-mono.
- Palette source: https://superaligned.to stylesheets (`--paper`, `--ink`, `--cobalt`, `--ok`, `--no`, `--mid`, `--tint`, `--tail`, ink colorway).
- Current code: `packages/tui/src/component/dialog-config.tsx`, `packages/tui/src/component/dialog-integration.tsx`, `packages/schema/src/config.ts`, `packages/schema/src/config/provider.ts`, `packages/core/src/plugin/provider/discovery.ts`, `packages/tui/src/theme/`.

---

## Planning Contract

### Key Technical Decisions

- **KTD1. A new `settings` route, not a dialog.** Add `{ type: "settings", focus?: string, back: Route }` to `Route` in `packages/tui/src/context/route.tsx` and a `<Match>` in `packages/tui/src/app.tsx`, mirroring `PluginRoute`. `Dialog` is a bounded overlay (max 116 columns) used by 20+ dialogs; widening it risks all of them.
- **KTD2. One setting registry drives the page and the command palette.** Each entry declares id, tab, group, label, description, kind (toggle, choice, number, text, list, action), source (`tui` or `server`), default, and read/write functions. The page renders tabs, rail, rows, search and changed markers from it; `command-palette.tsx` lists entries from it and deep-links with `focus`. `dialog-config.tsx`'s 35 entries move into it; each also declares a merge kind (KTD10).
- **KTD3. Generalize the server config write path.** `Config.Patch` in `packages/schema/src/config.ts` becomes a struct of optional `NullOr` fields covering the writable set (model, model_tiers, permission_mode, goal, compaction, experimental.subagent_depth, experimental.subagent_timeout, workflow, hooks, mcp servers, providers). `Config.update` in `packages/core/src/config.ts` folds each present key into a jsonc `modify` edit; `null` removes the key. Record fields (`providers.<id>`, `mcp.servers.<name>`, `hooks.<Event>`) are patched per entry; the TUI builds each entry by merging its edited fields into the raw global entry, so fields an editor does not show survive. `Config.update` returns only after the reload it triggers has completed, so callers can rely on the new state (e.g. the provider's integration existing). The endpoint path (`PATCH /api/experimental/config`) stays. `model` and tier values are written in the `provider/id` string form.
- **KTD3b. Editors read the raw global document.** Add `GET /api/experimental/config/global` returning the global file's parsed JSON before variable substitution and normalization. Provider, MCP, hook and verify-list editors prefill from it, never from `config.get` values, so `{env:VAR}`/`{file:path}` references are written back unchanged and project values are never promoted into global config.
- **KTD4. Validate before writing.** `Config.update` runs the patched text through the same `parseInfo` pipeline reload uses (substitute, normalize, decode) and fails with a typed error instead of writing a document reload would reject. If the global document already fails that pipeline before the patch, it returns a distinct "global config invalid" error, which the page shows as a banner. Row-level errors show on the row.
- **KTD5. API keys go through the existing integration key flow.** Every `providers.<id>` in config already registers an integration with a "key" method (`packages/core/src/config/plugin/provider.ts`), and `POST /api/integration/<id>/connect/key` stores the key in the credential table (`packages/core/src/credential.ts`). The wizard writes the provider via `config.update` first, then connects the key; it never puts a key in `Config.Patch`. Key values are never shown in rows or prefill fields. On edit, a literal `settings.apiKey` found in the raw global entry is moved to the credential store and dropped from the entry; an `{env:VAR}` reference is kept as is. When an edit changes the base URL's origin, the key step must be re-entered or explicitly cleared.
- **KTD6. A provider probe endpoint backs "test connection".** Factor the `GET {baseURL}/models` request out of `packages/core/src/plugin/provider/discovery.ts` into a reusable function and expose `POST /api/experimental/provider/probe` taking schema package, base URL, optional key and headers, returning status, latency, models with any reported context size, or the server's error. Anthropic-compatible probes send `x-api-key` and `anthropic-version`; the others send a bearer token. The key in the probe request is used once, never stored and never logged. Remote error text is stripped of control characters before it is returned. Many Responses and Anthropic proxies lack `/models`, so an empty model list is a normal outcome, not a failure.
- **KTD7. The wizard's model list is authoritative.** Selected models and their limits are saved under `providers.<id>.models` and the wizard writes `settings.discover: false`, because loopback discovery would otherwise re-add every model the user left unchecked. The Models step also lets the user type a model id by hand when the probe returned none. Disable writes `disabled: true` on every model of the provider.
- **KTD8. Schema choices map to three packages.** OpenAI Chat Completions → `@supercode/ai/providers/openai-compatible`; OpenAI Responses → `@supercode/ai/providers/openai-compatible-responses`; Anthropic Messages → `@supercode/ai/providers/anthropic-compatible`. `usesAPIKeyAuth` in `packages/core/src/model-resolver.ts` gains the Responses package so a keyless Responses provider resolves with no auth instead of failing with a missing credential.
- **KTD9. Provider ids are slugs of the name and cannot shadow catalog providers.** The name step rejects ids already known as integrations (`integration.list`, which covers inactive catalog providers) or in config; editing keeps the id fixed.
- **KTD10. Override badges follow each key's merge rule.** Each registry entry declares a merge kind. `latest` keys (model, permission_mode) compare the global value with `Config.latest` over `client.api.config.get()` entries. `leaf` keys (compaction, goal, workflow, experimental) compare per leaf path. `record` keys (`providers.<id>`, `mcp.servers.<name>`) compare per id. `additive` keys (hooks) never show a badge; project handlers are listed as read-only "from project" rows.
- **KTD11. Two V2 theme documents built on hue scales.** Add `supercode-dark` and `supercode-light` as V2 `ThemeDocument`s whose `hue.neutral/accent/interactive` scales come from the palette table; syntax, markdown and diff tokens reference `$hue.*` steps. Display names are "Supercode Dark" and "Supercode Light"; the default is `supercode-dark`. The 32 V1 assets, `DEFAULT_THEMES`, the old `supercode` V2 asset and the `system` theme are removed.
- **KTD12. Theme is a plain setting.** Drop `theme.mode` from the TUI config schema and the terminal-palette probing (`packages/tui/src/theme/system.ts`, OSC handling in `packages/tui/src/context/theme.tsx`), plus the `theme.switch_mode` and `theme.mode.lock` keybinds. A user theme that defines both modes shows its dark mode. A saved theme name that no longer exists falls back to `supercode-dark`.
- **KTD13. Theme preview never writes config.** Add a store-only `themes.preview(name | undefined)`; the picker previews on highlight and calls `themes.set` only on Enter. `dialog-theme-list.tsx` uses the same API.
- **KTD14. Providers tab has two groups.** "Custom" (config-declared providers with a non-catalog id, plus "+ Add custom provider…") and "Connected" (catalog integrations, opening today's connect flow from `dialog-integration.tsx`).
- **KTD15. MCP and hooks edit as field rows, not wizards.** Enter on an MCP server or hook opens a sub-list of field rows with Save and Remove rows. Local servers: command (array), cwd, environment, disabled. Remote servers: url, headers, disabled. Hooks: command, matcher, timeout. `environment` and `headers` values are masked in rows and descriptions and left out of search; descriptions recommend `{env:VAR}` references. Restart uses the existing connect/disconnect endpoints, never the runtime-only add/remove endpoints.
- **KTD16. The page owns a `settings` keymap mode.** The route pushes its own mode so global session bindings do not fire while it is open; Esc cancels an inline edit, pops the sub-screen, clears search, or returns to `back`, in that order. Typing starts a search only when no row is in inline edit; inside an edit, keys go to the field.
- **KTD17. Provider status is derived, not stored.** "Key not saved" means the provider's integration has no credential and its config has no `{env:}` key reference; "last test failed" lives in page memory for the session only.

### High-Level Technical Design

```mermaid
flowchart LR
  subgraph TUI
    P[Settings page route] --> R[Setting registry]
    P --> W[Provider wizard]
    R -->|source tui| C[cli.json via config.update]
    R -->|source server| S[client.api.config.update]
    R --> T[themes.preview / set]
    W --> PR[client provider.probe]
    W --> S
    W --> K[client integration.connect.key]
  end
  S --> CU[Core Config.update: validate, jsonc edit, reload]
  CU --> RL[config.updated → providers, MCP, hooks re-derive]
  K --> CR[(Credential table)]
  PR --> EP[Remote /models]
```

Wizard states:

```mermaid
stateDiagram-v2
  [*] --> Schema
  Schema --> URL: pick
  URL --> Key: valid URL
  Key --> Test: key or skip
  Test --> Models: probe ok
  Test --> Models: probe failed, save anyway
  Models --> Name: models chosen, limits filled
  Name --> Save: unique id
  Save --> [*]: config written, key connected
  URL --> Schema: esc
  Key --> URL: esc
  Test --> Key: esc
  Models --> Test: esc
  Name --> Models: esc
  Schema --> [*]: esc (nothing written)
```

Save order: patch `providers.<id>` (returns after reload, KTD3) → connect key (if entered) → on key failure the provider stays and its row shows "key not saved" with Enter to retry.

### Assumptions

- The scoping confirmation was skipped at the user's request; these are the inferred bets.
- Every requirement R1–R28 is in scope for this plan; nothing is split into a follow-up.
- Provider ids use hyphenated slugs; theme ids are `supercode-dark` and `supercode-light`.
- Rebinding in the Keys tab captures the next key press; Backspace resets to the default; a binding already used by another command shows a warning but is allowed.
- `ConfigEntry` from `config.get` identifies which documents are global versus project; if it does not, U5 adds that field.
- Removing `theme.mode` from `cli.json` is tolerated by the CLI config migration (unknown keys dropped); verify in U4.

### Open Questions

**Deferred to implementation (non-blocking)**

- The ported TUI "Permissions" setting (`session.permissions`: prompt/autoaccept) overlaps with the ask/auto mode. U6 moves it to the Agent tab beside Default mode with distinct labels; fold it into ask/auto only if the two turn out to control the same prompts.

### Sequencing

U1 → U2 (server) and U3 → U4 (themes) are independent tracks; U5 needs U1; U6 needs U5 and U4; U7–U9 need U5; U10 is last.

---

## Implementation Units

| U-ID | Title | Key files | Depends on |
|---|---|---|---|
| U1 | Generalize config write path | `packages/schema/src/config.ts`, `packages/core/src/config.ts` | — |
| U2 | Provider probe endpoint | `packages/core/src/plugin/provider/discovery.ts`, `packages/protocol/src/groups/provider.ts` | U1 |
| U3 | Supercode theme pair | `packages/tui/src/theme/` | — |
| U4 | Theme as plain setting + preview | `packages/tui/src/context/theme.tsx`, `packages/tui/src/config/index.tsx` | U3 |
| U5 | Settings route, shell and registry | `packages/tui/src/component/settings/`, `packages/tui/src/context/route.tsx` | U1 |
| U6 | TUI-side tabs and Keys | `packages/tui/src/component/settings/registry-tui.ts` | U4, U5 |
| U7 | Server-side tabs | `packages/tui/src/component/settings/registry-server.ts` | U5 |
| U8 | Providers tab and wizard | `packages/tui/src/component/settings/providers/` | U2, U5 |
| U9 | MCP and hooks editors | `packages/tui/src/component/settings/mcp.tsx`, `hooks.tsx` | U7 |
| U10 | Remove old modal, docs, smoke | `packages/tui/src/component/dialog-config.tsx`, `script/smoke/tui-smoke.sh` | U6–U9 |

### U1. Generalize config write path

**Goal:** `config.update` writes any setting the page needs to the global config, validated, with `null` meaning unset.
**Requirements:** R8, R10–R14, R17, R21, R22.
**Dependencies:** none.
**Files:** `packages/schema/src/config.ts` (Patch), `packages/core/src/config.ts` (update, raw global read), `packages/server/src/handlers/config.ts`, `packages/protocol/src/groups/config.ts` (error types, `config.global` endpoint), regenerated `packages/protocol/openapi.json` and `packages/client/src/**/generated/*`, `packages/core/test/config/update.test.ts`.
**Approach:** Extend `Patch` per KTD3 with nested optional structs for `goal`, `compaction`, `experimental`, `workflow`, and per-entry record patches for `providers`, `mcp.servers` and `hooks`. Fold the patch into a list of `[path, value]` edits applied with jsonc `modify`, validate the result with `parseInfo` before writing (KTD4), keep the existing lock, and wait for the triggered reload before returning. Add the raw global read (KTD3b).
**Patterns to follow:** existing `shell` edit in `Config.update`; `null`-removes convention.
**Test scenarios:**
- Patching `model` and `goal.auto_continue` together writes both keys and keeps comments in a jsonc file.
- Patching `providers.localai` with a full entry adds it without touching `providers.other`.
- `providers.localai: null` removes only that provider.
- `hooks.BeforeTool` with two handlers replaces that event's list and leaves other events.
- An invalid value (e.g. `workflow.max_parallel: 0`) fails with a typed error and leaves the file byte-identical.
- A patch against a missing global file creates `supercode.jsonc`.
- A legacy-shaped global file that reload accepts can still be patched.
- A global file that already fails parsing makes every patch return "global config invalid" and leaves the file unchanged.
- `config.global` returns `{env:TOKEN}` placeholders unexpanded.
- `update` resolves only after the new value is visible through `config.get`.
- After a write, `config.updated` is published and a configured provider is available from the provider service without restart.
**Verification:** core tests pass; the TUI client exposes the widened patch type.

### U2. Provider probe endpoint

**Goal:** The wizard can test a base URL and key and list its models before anything is saved.
**Requirements:** R17, R19, R20.
**Dependencies:** U1.
**Files:** `packages/core/src/plugin/provider/discovery.ts` (extract request), new `packages/core/src/provider/probe.ts`, `packages/protocol/src/groups/provider.ts`, `packages/server/src/handlers/provider.ts`, generated client, `packages/core/test/provider-probe.test.ts`.
**Approach:** KTD6. Reuse the discovery request and response decoding; add the Anthropic header variant; a 5-second timeout; return `{ ok, status, ms, models: [{ id, context? }], error? }`. Only `http`/`https` URLs are accepted; the key is excluded from request logging.
**Test scenarios:**
- A local HTTP fixture returning two models yields `ok: true` with both ids and a context size where reported.
- A 401 yields `ok: false` with status 401 and the server's message.
- Connection refused yields `ok: false` with a readable error, not a thrown defect.
- The Anthropic schema sends `x-api-key` and `anthropic-version`, not a bearer header.
- A `file:` URL is rejected with a validation error.
- The key passed to the probe does not appear in the credential table afterwards.
**Verification:** discovery tests still pass unchanged; probe tests pass.

### U3. Supercode theme pair

**Goal:** Ship `supercode-dark` and `supercode-light` as the only built-in themes.
**Requirements:** R24, R25.
**Dependencies:** none.
**Files:** add `packages/tui/src/theme/assets/supercode-dark.json`, `packages/tui/src/theme/assets/supercode-light.json`; delete the 32 V1 assets, `packages/tui/src/theme/assets/v2/supercode.json` and `DEFAULT_THEMES` in `packages/tui/src/theme/v1.ts`; update `packages/tui/src/theme/index.ts`; move the old dual-mode `supercode` V2 document, the V1 legacy `assets/supercode.json` and a few V1 themes under `packages/tui/test/fixture/themes/` for select, resolve and migration tests; replace `getSupercodeTheme()` with a `builtinTheme(name)` accessor; export `hueScale` from `packages/theme/src/tui/v1-migrate.ts`. Update tests: `packages/tui/test/theme.test.ts`, `packages/tui/test/theme/v2/select.test.ts`, `resolve.test.ts`, `v1-migrate.test.ts`, `component.test.ts`, `types.typecheck.ts`, `packages/tui/test/component/terminal-pane-theme.test.ts`, `packages/tui/test/cli/tui/theme-mode.test.tsx`, `packages/theme/test/theme.test.ts`.
**Approach:** KTD11. Build 9-step `accent`, `interactive` and status hue scales with the exported `hueScale`, and the `neutral` scale by interpolating the palette's background, surface, border and text anchors; commit the literal hex scales into the JSON assets, then author full `base` tokens by reference. Follow the semantic-token rules in `AGENTS.md`.
**Test scenarios:**
- Both documents parse and resolve; every required token resolves to an RGBA value.
- `background.base`, `text.base` and accent resolve to the palette hex values for each theme.
- `allThemes()` lists exactly the two built-ins plus discovered user themes.
- A user theme file named `supercode-dark.json` overrides the built-in (existing precedence).
- Text on background meets 4.5:1 contrast and muted text 3:1 in both themes.
- V1 migration tests still pass against the fixture V1 themes (user V1 theme files keep loading).
**Verification:** theme tests pass; `bun run build` succeeds and the binary is smaller.

### U4. Theme as plain setting and preview

**Goal:** The theme is chosen by name only, and previews never write config.
**Requirements:** R26, R27, R28, AE4.
**Dependencies:** U3.
**Files:** `packages/tui/src/context/theme.tsx`, `packages/tui/src/theme/system.ts` (delete), `packages/tui/src/config/index.tsx` (drop `theme.mode`), `packages/cli/src/config/schema.ts` and migration, `packages/tui/src/config/keybind.ts` and `packages/tui/src/config/v1/keybind.ts` (drop mode keybinds and their legacy mappings), `packages/tui/src/component/dialog-theme-list.tsx`, `packages/tui/test/cli/tui/theme-mode.test.tsx` (rewrite), `packages/tui/test/context/theme-preview.test.tsx`.
**Approach:** KTD12 and KTD13. Remove palette probing and mode locking; pick a dual-mode user theme's dark mode; add `preview`; fall back to `supercode-dark` for unknown names.
**Test scenarios:**
- Covers AE4. Preview `supercode-light` from dark, cancel: the rendered theme is dark and `cli.json` was never written.
- Preview then commit writes `theme.name` once.
- A `cli.json` with `theme.mode: "light"` loads without error and is ignored.
- A saved name of a removed theme (e.g. `tokyonight`) renders `supercode-dark`.
- A user theme with only a light mode renders its light mode.
**Verification:** TUI tests pass; no reference to `terminalMode`, `system` theme or mode keybinds remains.

### U5. Settings route, shell and registry

**Goal:** `/settings` opens the full-screen page with tabs, rail, rows, description, search, changed markers, override badges and Esc handling.
**Requirements:** R1–R8, AE1.
**Dependencies:** U1, U4.
**Files:** `packages/tui/src/context/route.tsx`, `packages/tui/src/app.tsx`, new `packages/tui/src/component/settings/page.tsx`, `tab-bar.tsx`, `rows.tsx`, `registry.ts`, `overrides.ts`; `packages/tui/src/context/keymap.tsx` (mode), `packages/tui/src/component/command-palette.tsx`; tests `packages/tui/test/component/settings-page.test.tsx`, `packages/tui/test/component/settings-overrides.test.ts`.
**Approach:** KTD1, KTD2, KTD10, KTD16. Rows use one line each: label (capped width), value, changed dot, warning or override badge. Search is fuzzy over label, keywords and description of all registry entries, grouped by tab; Enter jumps; zero matches shows `No settings match "<query>"`. Typing starts search only outside inline edits (KTD16). Toggles and short choices cycle in place; long choices open a sub-list; text rows edit inline; clearing writes `null`. Server writes show a pending state until the call resolves and revert with an error on failure.
**Test scenarios:**
- `/settings` renders the tab bar, the first tab's rows and the footer hints at 80 and 160 columns.
- ←/→ switch tabs; Tab moves between rail groups on a multi-group tab.
- A row whose value differs from its default shows the changed marker; resetting removes it.
- Typing "tier" shows matches from the Models tab grouped under it; Enter lands on that row in that tab.
- Covers AE1. Global `permission_mode: ask`, project `auto`: the row shows `ask` and "overridden by project → auto".
- A server write that fails shows the error on the row and restores the previous value.
- Esc cancels an inline edit, then closes a sub-list, then clears search, then returns to the previous route (session or home).
- Typing inside an inline text edit changes the field and does not start a search.
- A query with no matches shows the empty-state line instead of rows.
- A "global config invalid" error shows a banner and leaves TUI-side rows editable.
- Hooks rows from the project show "from project" and no override badge; a project `compaction.buffer` does not badge the global `compaction.auto` row.
- A command palette setting entry opens the page focused on that row.
**Verification:** page tests pass; the old `DialogConfig` is no longer reachable from `/settings`.

### U6. TUI-side tabs and Keys

**Goal:** General, Appearance and Keys tabs cover every current modal setting, the theme picker and rebinding.
**Requirements:** R9, R15, R26–R28.
**Dependencies:** U5.
**Files:** `packages/tui/src/component/settings/registry-tui.ts`, `packages/tui/src/component/settings/keys.tsx`, `packages/tui/src/component/settings/theme-row.tsx`; tests `packages/tui/test/component/settings-tui.test.tsx`, update `packages/tui/test/config-v2.test.tsx`.
**Approach:** Port all 35 `dialog-config.tsx` entries into the registry (minus "Color mode"), grouped into General and Appearance. The theme row opens a sub-list with live preview (U4). Keys lists `Definitions` by group with the current binding; Enter captures the next key, Backspace resets.
**Test scenarios:**
- Each of the 34 ported settings is findable by search and writes the same `cli.json` path as before.
- Changing scroll speed with → twice writes the stepped value clamped to its max.
- Theme sub-list previews on highlight and commits on Enter.
- Rebinding `session.new` to `ctrl+t` writes `keybinds["session.new"]` and the new key opens a session.
- A key already bound elsewhere shows a warning on the row.
- Backspace on a rebound command removes the override.
**Verification:** tests pass; `settings` data assertions in `config-v2.test.tsx` target the registry.

### U7. Server-side tabs

**Goal:** Models, Agent and Workflows tabs edit global server settings.
**Requirements:** R10, R11, R12, R23.
**Dependencies:** U5.
**Files:** `packages/tui/src/component/settings/registry-server.ts`, `packages/tui/src/component/settings/list-editor.tsx`; tests `packages/tui/test/component/settings-server.test.tsx`.
**Approach:** Model and tier rows open a sub-list of available models (`data.location.model.list`). Agent: default permission mode (updates the TUI's configured mode after write), goal auto-continue/auto-complete, compaction auto/keep tokens/buffer, subagent depth and timeout. Workflows: verify commands as an ordered list editor (add, edit, remove, move up/down), max parallel, max tasks.
**Test scenarios:**
- Picking a default model writes `"model": "provider/id"` to the global file and the row shows it.
- Setting the fast tier to a model sends `model_tiers.fast` only.
- Toggling default mode to auto sends `permission_mode: "auto"` and the next new session starts in Auto.
- Adding, reordering and removing a verify command sends the full ordered list each time.
- `max_parallel` rejects 0 inline without calling the server.
**Verification:** tests pass against the fixture client; values round-trip after a reload event.

### U8. Providers tab and wizard

**Goal:** Add, edit, disable and remove custom providers from the TUI; connected catalog integrations stay reachable.
**Requirements:** R16–R23, AE2, AE3, F1.
**Dependencies:** U2, U5.
**Files:** `packages/tui/src/component/settings/providers/tab.tsx`, `wizard.tsx`, `schemas.ts`, `packages/core/src/model-resolver.ts`; tests `packages/tui/test/component/settings-providers.test.tsx`, `packages/core/test/config-provider-roundtrip.test.ts`.
**Approach:** KTD5–KTD9, KTD14 and the wizard state diagram. Rows show URL, schema, model count and status (KTD17). Edit re-runs the wizard prefilled from the raw global entry (KTD3b) and merges its fields into that entry; an unchanged key step keeps the stored key unless the URL origin changed (KTD5). Disable sets every model `disabled: true`; Remove requires pressing the remove key twice (as connection deletion in `dialog-integration.tsx` does), then patches `providers.<id>: null` and removes its credentials. Also add the Responses package to `usesAPIKeyAuth` (KTD8).
**Test scenarios:**
- Covers F1. Schema → URL → key → probe (2 models) → keep both, set a missing context limit → name "localai" → config patch contains `package`, `settings.baseURL` and both models with limits, then `connect/key` is called.
- Covers AE3. After saving with a key, the patch body contains no key and the global config file has no key string.
- Covers AE2. Probe returns connection refused: the step shows the error and "save anyway"; saving adds the provider with a warning marker.
- Esc on the first step writes nothing; Esc on later steps goes back one step with values kept.
- The name step rejects "openai" (catalog id) and an existing custom id.
- Editing a provider keeps its id and prefills URL, schema and models; skipping the key step does not call `connect/key`.
- Remove needs two presses, then deletes the config entry and its credential.
- The saved entry has `settings.discover: false`; against a loopback fixture, a model left unchecked is not selectable after a discovery refresh.
- With no models from the probe, typing an id by hand adds it with the limits entered.
- A hand-written provider with custom `headers` and a model with `capabilities` keeps both after editing only its URL.
- Editing a provider whose headers contain `{env:TOKEN}` writes the placeholder back unchanged.
- Editing a provider with a literal `settings.apiKey` leaves no key in the file and a credential row holding it.
- Changing the URL to another host with the key step skipped forces a key re-entry or clear.
- A keyless Responses provider resolves with no auth (core test).
- Patch then `connect/key` back to back on a real server stores the key (core test).
- Integration: a saved provider's models appear in the model picker after the reload event, with no restart.
**Verification:** tests pass; the smoke step in U10 adds a provider against the mock server.

### U9. MCP and hooks editors

**Goal:** Hooks and MCP tabs list, add, edit and remove entries; MCP shows status and can restart.
**Requirements:** R13, R14.
**Dependencies:** U7.
**Files:** `packages/tui/src/component/settings/mcp.tsx`, `packages/tui/src/component/settings/hooks.tsx`; tests `packages/tui/test/component/settings-mcp-hooks.test.tsx`.
**Approach:** KTD15. Hooks: one group per event with its handlers, reusing U7's list editor; project handlers are read-only rows. MCP: servers with scope and status from `mcp.list`; field rows per KTD15; Restart calls disconnect then connect with a pending row state.
**Test scenarios:**
- Adding a BeforeTool hook sends `hooks.BeforeTool` with the new handler appended.
- An empty hook command blocks Save with an inline error.
- Adding a local MCP server sends `mcp.servers.<name>` and the row shows its status after reload.
- Disabling a server writes `disabled: true`; Restart calls disconnect then connect.
- `environment` and `headers` values render masked and do not match searches.
- A project-scoped server shows the override badge and cannot be removed from the page.
**Verification:** tests pass.

### U10. Remove old modal, docs and smoke

**Goal:** One settings surface, documented and covered end to end.
**Requirements:** R1, R9, R24.
**Dependencies:** U6, U7, U8, U9.
**Files:** delete `packages/tui/src/component/dialog-config.tsx`; update `packages/tui/src/app.tsx`, `packages/tui/src/config/keybind.ts` (bind `supercode.settings` to `<leader>,`), `README.md`, `docs/upstream.md`, `docs/workflows.md` (hooks/config pointers), `script/smoke/tui-smoke.sh`, `script/smoke/mock-openai.ts`.
**Approach:** Smoke adds: open `/settings`, switch to Providers, run the wizard against the mock server, check the global config has the provider and no key, pick its model in `/models`, preview and cancel a theme, set default mode to auto.
**Test scenarios:**
- Test expectation: covered by the smoke steps above plus the full TUI suite.
**Verification:** smoke passes on the real binary; no import of `dialog-config` remains.

---

## Verification Contract

- `bun run check` at the repo root (lint and typecheck) passes.
- `bun run test` passes in `packages/schema`, `packages/core`, `packages/protocol`, `packages/server`, `packages/client` and `packages/tui` (tests are never run from the root).
- `packages/protocol` and `packages/client` are regenerated (`bun run generate` in each) after schema or endpoint changes, with no uncommitted diff afterwards.
- `bun run build`, then `SUPERCODE_BIN=packages/cli/dist/supercode script/smoke/tui-smoke.sh` and `script/smoke/workflow-smoke.sh` pass.
- CI (`check` and `test` workflows) is green on the pushed commit.

## Definition of Done

- R1–R28 and AE1–AE4 are implemented and each is covered by a test or smoke step named in its unit.
- No config file written by the page or the wizard contains an API key.
- Only `supercode-dark`, `supercode-light` and user theme files appear in the theme picker.
- `dialog-config.tsx`, the 32 V1 theme assets, `theme/system.ts` and the mode keybinds are gone, with no dead references.
- No abandoned experimental code, debug output or unused helpers remain in the diff.
- README and `docs/upstream.md` describe the settings page, custom providers and the theme pair.
