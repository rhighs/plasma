---
title: TUI Chrome Cut — Clean Status Line, No Sidebar, Quiet Tabs, Honest Cost Plan
type: refactor
status: active
date: 2026-10-12
---

# TUI Chrome Cut — Clean Status Line, No Sidebar, Quiet Tabs, Honest Cost Plan

## Summary

Cut the TUI down to what earns its space, in the same direction as the recent transcript compaction: one clean status line under the prompt with nothing beneath it, no sidebar concept at all (session pane and vertical tab rail), a quiet titles-only tab strip, a "Working" indicator aligned with the transcript, an in-house spinner instead of the vendored one, cost that refuses to print money it does not know, and an F1 help sheet that lists every `ctrl+x` command.

Six user-decided positions shape the plan: cost is hidden when the model has no price data (never a fake `$0.00`); the sidebar goes entirely including the vertical tab layout, discarding the in-flight sidebar work in the working tree; informational toasts die while error and warning toasts stay; tabs are restyled to titles-only with the active tab marked; the F1 help must enumerate all leader commands; and the requested split-pane code explorer is filed as a ticket (`END-1087`) rather than built here.

---

## Problem Frame

The prompt block currently stacks four surfaces where one belongs: the input, a command-hint line rendered from the live keymap, a status line (model, context, usage, cost, path), and — on the home route — a failure row reporting `⊙ N MCP failed` with its shortcut. That failure row is also the only consumer of the `home.footer.status` extension point. A screenshot of the live TUI shows the failure row as the last line of the prompt block, which is what prompted this pass.

The session sidebar is a second, competing home for identity and status: a 42-column right pane rendering session details, context ramp, MCP state and agent state, plus two extension points (`sidebar.content`, `sidebar.footer`) that the team and orchestration feature plugins claim. It duplicates what the status line, `/status`, `/context`, `/mcps` and the agents surface already show, and its `auto` mode changes the layout of every wide terminal. The vertical tab layout reuses the same width constant and rail controls, so "no sidebar" is only half-done if the rail survives.

Two defects sit on top of the cut. The live "Working" line indents itself one column (`paddingLeft={1}`) while transcript rows start at the pane gutter, so the indicator reads as nested inside a block it does not belong to. `liveMeta` formats money whenever cost is a number, so the live line prints `$0.00` for every session on a provider whose models carry no prices — the schema defaults `Model.Info.cost` to `[]`, and a provider defined only in user config (Varco) is absent from the models.dev snapshot unless the user declares `cost`. Verified against the local database: 37,383 assistant messages carry tokens, total recorded cost is `0.0`.

Finally, discovery: the F1 help sheet renders only the nine entries in `SHORTCUT_SURFACES`, so most leader commands are invisible — a user discovered `ctrl+x t` by accident.

---

## Requirements

- R1. The prompt block shows the input, its divider, and one status line. Nothing renders below the status line: no command-hint row, no MCP/plugin failure row, no stray notifier row.
- R2. Session status the removed rows carried stays reachable elsewhere: MCP and plugin failures keep their existing error toasts and their dialogs (`mcp.list`, `plugins.list`); the shortcuts they advertised remain discoverable in F1 help and in the command palette.
- R3. Copying to the clipboard succeeds silently. Only an unconfirmed copy (OSC 52 sent to a terminal that did not confirm support) and a hard copy failure produce a notice.
- R4. The session sidebar ceases to exist as a concept: no route, no view, no feature plugins, no config key, no keybinding, no keymap command, no settings row, no layout constant, and no `sidebar.*` extension points.
- R5. The vertical tab layout ceases to exist as an option: tabs render as a horizontal strip only. Its config key, settings row, rail component, and layout helpers go with it.
- R6. Removed keybind ids remain parseable: `session.sidebar.toggle` becomes a reserved tombstone so saved configurations and the v1 migration path keep working.
- R7. The horizontal tab strip is restyled to a quiet, titles-only strip: muted inactive titles, the active tab in base text marked by an underline, a running session marked by a small animated indicator where the status cell sits, and no glow sweep, shimmer, marquee, or numbered cells by default.
- R8. The restyle keeps the strip's behavior contract: adaptive width fitting, drag-reorder, middle-click and hover close, right-click context menu, and the tabs' existing enable/disable and per-directory scope settings.
- R9. The restyle preserves the animation gate: with `animations: false` the strip renders statically (zero repaint passes) and the running indicator is a static glyph.
- R10. The "Working" live indicator starts at the same left column as transcript rows, at both the narrow and wide gutters.
- R11. The vendored `opentui-spinner` component and the hand-rolled knight-rider module are replaced by an in-house spinner with the same call-site footprint (the existing `Spinner` component and its callers), the same static fallback when animations are off, and repaint costs within the existing render budget.
- R12. Cost renders only when it is knowable: a session whose model carries no price data shows no money symbol anywhere (status line and live line), while a session with price data shows the same accumulated family cost as today.
- R13. F1 help lists every command that has a leader (`ctrl+x`) binding, with its key and title, and still lists the general shortcut surface. The list derives from the live keymap, so it cannot drift.
- R14. Every removal keeps the repository green: `bun run check` at the root, `bun test` in the affected packages, and the generated-client check untouched.
- R15. Documentation that names removed surfaces is updated in the same change (`README.md`, `docs/settings.md`, `docs/cheatsheet.md`, `docs/workflows.md`, `docs/tui-interfaces.md`).

---

## Scope Boundaries

**In scope**

- The prompt hint row, the home footer failure row, and informational copy toasts.
- The session sidebar and the vertical tab rail, completely.
- The horizontal tab strip's visual language.
- The live indicator's alignment and the cost gate.
- The spinner implementation.
- F1 help completeness for leader commands.
- Docs and tests that assert on any of the above.

**Deferred to Follow-Up Work**

- The split-pane code explorer / editor (`END-1087`, filed on the `supercode` board). Not built here — it needs its own design pass and a free keybind (`ctrl+x d` is taken by `review.open`).
- `feature-plugins/orchestration`'s `TaskTree` and `ChannelList`, which lose their only mount with the sidebar. They are removed from the plugin's slot claims here (they cannot render anywhere else); whether the components are deleted or promoted to a panel is a follow-up decision.
- Whether `home.footer` keeps existing as an empty mount for external plugins. This plan leaves the mount in `routes/home.tsx` and deletes only the builtin that fills it, so an external plugin can still claim it.

**Outside this product's identity**

- Reintroducing a right-hand information pane under a different name.
- A plugin-facing migration shim for the removed `sidebar.*` slots; the plugin API is documented as coarse and host-owned.

---

## Key Technical Decisions

**D1. Delete the sidebar view, keep the pane machinery.** `component/session-frame.tsx` arbitrates session | terminal | panel in the right pane and is the only consumer of `routes/session/sidebar.tsx`. Removing the sidebar deletes the route, the four `feature-plugins/sidebar/*` plugins, the team plugin (whose only content is `sidebar.content`), and the two orchestration claims, but leaves the terminal and panel paths untouched. Rationale: the terminal pane and orchestration panels share this code and are live features.

**D2. Tombstone the keybind, do not delete the id.** `config/keybind.ts` throws `Unrecognized keybind` for ids missing from `Definitions`, so deleting `session.sidebar.toggle` would break saved `cli.json` files. The repository's established pattern is `keybind("none", "Deprecated: …", { reserved: true })`, which also keeps the v1 `sidebar_toggle` rename in `config/v1/keybind.ts` working and hides the entry from the Keys settings tab (it filters descriptions starting with "Deprecated").

**D3. Let removed config keys vanish silently.** The config schema strips unknown keys on decode (precedent: the removed `mini` block, `session.permissions`, `theme.mode`), so `session.sidebar` and `tabs.layout` need no migration of their own. Two consequences to honour: `packages/cli/src/config/migrate.ts` must stop emitting `session.sidebar` from legacy `kv.sidebar`, and the CLI config test that asserts the migrated object must be updated.

**D4. Remove the properties, not just the code paths.** `sidebar.content` and `sidebar.footer` leave `SlotMap` in `packages/plugin/src/tui/context.ts` in the same change as the claims, because the plugin package type-checks builtins against those paths. `home.footer`/`home.footer.status` stay in `SlotMap`; `home.footer.status` keeps no builtin consumer but remains a documented extension point on the home route.

**D5. The tab strip keeps its behavior, loses its theater.** The restyle removes the number cell (`sessionTabNumberLabel`), the `TabPulse` sweep and glow, `title_shimmer`, and the hover marquee from the horizontal strip, replacing the status cell with a one-cell inline spinner and adding an underline renderable under the active tab. `TabPulse` stays in the tree because `retry-provider` and the shimmer components share its envelope math; only the horizontal strip's use of it goes. The width-animation envelope (`createAnimatable` + `seedSessionTabMotion`) stays — it prevents layout flash on membership change and is not decoration.

**D6. Cost is gated at the call site, not in money formatting.** `liveMeta` already treats `undefined` as "omit" and `promptStatus` already hides falsy cost, so the fix is to pass `undefined` when the session's model is unpriced. The price signal comes from the resolved `Model.Info.cost` array (`cost.length === 0` means the provider declares no pricing; an all-zero array means genuinely free), matching the existing precedent in `component/dialog-model.tsx`. One small TUI helper holds the rule so the prompt status and the live line cannot diverge; the model lookup pattern already exists in `context/local.tsx`.

**D7. Copy notices become failure-only.** `copyNotice` currently returns the caller's success payload for a confirmed copy and a warning for an unconfirmed one. It changes to return `undefined` for a confirmed copy, and each call site guards before showing. This keeps the toast API strict (no `undefined` payloads) and leaves every error path intact.

**D8. The in-house spinner is a component, not a registered intrinsic.** The two intrinsic `<spinner>` call sites and the ~18 `Spinner` call sites collapse onto the existing `component/spinner.tsx` wrapper, which already owns the static fallback and the layout comment about bare spinners shrinking to zero width. This removes the `opentui-spinner` dependency, `register-spinner.ts`, and the unused `ui/spinner.ts` knight-rider module, and removes the `registerSupercodeSpinner()` calls in `app.tsx`, `component/spinner.tsx` and `component/session-tabs.tsx`. Frame choice and cadence are implementation details, constrained by R9 and R11.

**D9. F1 help derives from the keymap, not a second list.** The shortcut lookup gains a leader-filtered accessor built from the raw binding sequences (first stroke's token name is `leader`, which stays correct when the leader key is remapped), and the help dialog gains a keys section that walks the reachable commands and renders those with a leader binding, grouped by the command's own group. A hand-maintained list would drift immediately.

---

## Implementation Units

### U1. Cut the prompt hint row and the home failure row

**Goal.** Nothing renders below the status line; the surfaces that the removed rows advertised stay reachable.

**Requirements.** R1, R2

**Files.**
- `packages/tui/src/component/prompt/index.tsx`
- `packages/tui/src/component/prompt/hints.tsx` (delete)
- `packages/tui/src/feature-plugins/home/footer.tsx` (delete)
- `packages/tui/src/plugin/builtins.ts`
- `packages/tui/src/util/shortcuts.ts`
- `packages/tui/test/prompt/prompt-look.test.tsx`
- `packages/tui/test/component/prompt-hints.test.ts`
- `packages/tui/test/feature-plugins/home-footer.test.ts`
- `packages/tui/test/app-lifecycle.test.tsx`
- `packages/tui/test/component/brand.test.tsx`

**Approach.** Remove the `PromptHints` render from the prompt component and delete the component. Delete the `HomeFooter` builtin and its registration; keep the `home.footer` mount in `routes/home.tsx` and both slot paths in `SlotMap` so external plugins can still claim them (D4). `SHORTCUT_SURFACES` stays — F1 help consumes it (U10) — but its doc comment must stop describing a hint line. The MCP-failure toast in `app.tsx` and the `mcp.list` / `plugins.list` dialogs are the retained reachability path for R2.

**Patterns to follow.** Other builtin removals in `plugin/builtins.ts`; the `home.footer` root-takeover comment in the deleted file explains the mount contract that must keep holding.

**Test scenarios.**
- `prompt-look.test.tsx`: rewrite the block that waits for `ctrl+p commands` to assert the status line is the last line of the prompt block and that no hint text appears in the frame at 44, 80, and 120 columns.
- `prompt-hints.test.ts`: delete the hint-fitting assertions; keep any coverage of `resolveShortcutSurfaces` by moving it next to the remaining consumer's test (`brand.test.tsx` already exercises it through `helpSections`).
- `home-footer.test.ts`: delete with the builtin.
- `app-lifecycle.test.tsx`: the MCP-failure frame assertion becomes "the failure row is absent while the failure toast still fires once"; keep the toast assertions and drop the `!frame.includes("1 plugin failed")` waits that only the deleted row satisfied.
- `brand.test.tsx`: `helpSections` still renders a shortcuts section after the surface-list changes.

**Verification.** A live session frame contains exactly one row after the divider; a failure injected into the MCP list produces a toast and no status-area row.

---

### U2. Make copy silent on success

**Goal.** No `Copied to clipboard` notice; unconfirmed copies and failures still tell the user.

**Requirements.** R3

**Files.**
- `packages/tui/src/context/clipboard.tsx`
- `packages/tui/src/app.tsx`
- `packages/tui/src/util/selection.ts`
- `packages/tui/src/routes/session/index.tsx`
- `packages/tui/src/routes/session/form.tsx`
- `packages/tui/src/component/session-tabs.tsx`
- `packages/tui/src/component/dialog-integration.tsx`
- `packages/tui/src/ui/working-directory-actions.tsx`
- `packages/tui/test/copy-session-id.test.tsx`

**Approach.** `copyNotice` loses its success payload and returns either `undefined` (confirmed copy) or the existing `unconfirmedCopy` warning. Every call site guards the result before `toast.show` (D7). The selection-copy path in `app.tsx` (`renderer.console.onCopySelection`) and the copy-on-select release path are the two that produce the message the user sees most; both become silent. Hard failures keep their existing `toast.error`.

**Test scenarios.**
- `copy-session-id.test.tsx`: the success case asserts the frame contains no copy notice; the unconfirmed case still shows `Copy not confirmed`; the failure case still shows `Failed to copy session ID`.
- Selection copy: a successful selection copy leaves the last frame line unchanged (extend the existing selection fixture rather than adding a new harness).

**Verification.** Copying a session id, a selection, and a message all leave no notice; a simulated OSC-52-unconfirmed result still warns.

---

### U3. Delete the session sidebar

**Goal.** The session sidebar, its plugins, and its extension points no longer exist.

**Requirements.** R4, R6, R14

**Files.**
- `packages/tui/src/routes/session/sidebar.tsx` (delete)
- `packages/tui/src/feature-plugins/sidebar/context.tsx`, `footer.tsx`, `mcp.tsx`, `session.tsx` (delete, directory removed)
- `packages/tui/src/feature-plugins/team/index.tsx` (delete)
- `packages/tui/src/feature-plugins/orchestration/index.tsx`
- `packages/tui/src/plugin/builtins.ts`
- `packages/plugin/src/tui/context.ts`
- `packages/tui/src/component/session-frame.tsx`
- `packages/tui/src/routes/session/index.tsx`
- `packages/tui/src/config/index.tsx`
- `packages/tui/src/config/keybind.ts`
- `packages/tui/src/config/v1/keybind.ts`
- `packages/tui/src/component/settings/registry-tui.ts`
- `packages/cli/src/config/migrate.ts`
- `packages/tui/test/feature-plugins/sidebar-*.test.tsx` (delete)
- `packages/tui/test/feature-plugins/orchestration.test.ts`
- `packages/tui/test/config-v2.test.tsx`
- `packages/tui/test/component/settings-tui.test.tsx`
- `packages/tui/test/app-lifecycle.test.tsx`
- `packages/tui/test/session-revert.test.tsx`
- `packages/cli/test/config.test.ts`

**Approach.** Delete the view and its plugins, drop `SidebarTeam`/`SidebarSession`/`SidebarContext`/`SidebarMcp`/`SidebarFooter` from `builtins.ts`, and remove the two orchestration `prepend: "sidebar.content"` claims along with the now-unmounted `TaskTree` and `ChannelList` usage in that plugin (their components stay for the follow-up decision). In `session-frame.tsx`, remove the sidebar branch from right-pane selection, the `sidebarOpen` signal, the toggle command, the non-wide overlay rendering, and the `Sidebar` import; the terminal and panel paths and the resize handle stay. Remove the `session.sidebar` config key and its `Resolved` entry, tombstone `session.sidebar.toggle` (D2), drop the settings row, and stop emitting `session.sidebar` from the v1 migration (D3). Leave `SESSION_SIDEBAR_WIDTH` in `ui/layout.ts` alone in this unit — U4 owns the layout constants.

**Patterns to follow.** The which-key tombstone block in `config/keybind.ts`; the existing `SlotMap` doc comment in `packages/plugin/src/tui/context.ts` that frames paths as pricey API.

**Test scenarios.**
- `settings-tui.test.tsx`: entry count drops by the two removed rows; no entry exposes `session.sidebar`.
- `config-v2.test.tsx`: decoding a document containing `session: { sidebar: "auto" }` yields `session: {}`; the equality fixtures stop passing the removed key.
- `keybind` coverage: `session.sidebar.toggle` is reserved with default `"none"`, appears in no live surface, and the "every bound non-reserved id is referenced in `src/**`" test still passes.
- `app-lifecycle.test.tsx` / `session-revert.test.tsx`: fixtures stop passing `session: { sidebar: … }`; the app boots and the session frame renders with no sidebar column at 160 columns.
- `packages/cli/test/config.test.ts`: legacy `kv.sidebar` no longer produces a `session.sidebar` key.
- `orchestration.test.ts`: the plugin still registers its composer-top and panel claims after the sidebar claims go.

**Verification.** No `sidebar` identifier remains in `packages/tui/src` except the tombstone and layout constants slated for U4; the wide-terminal frame shows the transcript spanning the full width.

---

### U4. Delete the vertical tab rail

**Goal.** Tabs render as a horizontal strip only; the rail code and its option are gone.

**Requirements.** R5, R14

**Files.**
- `packages/tui/src/app.tsx`
- `packages/tui/src/component/session-tabs.tsx`
- `packages/tui/src/component/session-tabs-rail.tsx` (delete)
- `packages/tui/src/component/session-frame.tsx`
- `packages/tui/src/routes/session/index.tsx`
- `packages/tui/src/ui/layout.ts`
- `packages/tui/src/config/index.tsx`
- `packages/tui/src/component/settings/registry-tui.ts`
- `packages/tui/test/component/session-tabs-rail.test.tsx` (delete)
- `packages/tui/test/component/session-tabs-status.test.tsx`
- `packages/tui/test/ui/layout.test.ts`
- `packages/tui/test/config-v2.test.tsx`
- `packages/tui/test/app-lifecycle.test.tsx`

**Approach.** In `app.tsx`, drop the width storage, the resize handle, the `verticalTabsVisible` render, and the `verticalTabsWidth` prop threading; tabs render only through the horizontal branch when visible. In `session-tabs.tsx`, delete `VerticalSessionTabs` and the orientation switch, keeping the horizontal implementation and the shared status/layout model. In `ui/layout.ts`, delete `sessionTabsFitVertically`, `clampSessionTabsWidth`, `SESSION_TABS_COMPACT_WIDTH`, `SESSION_TABS_COMPACT_BREAKPOINT` and `SESSION_TABS_COMPACT_BREAKPOINT`'s dependents if unused after the strip restyle (U5 decides), and rename or inline `SESSION_SIDEBAR_WIDTH`/`SESSION_SIDEBAR_MAX_WIDTH` so no constant carries a dead concept in its name. Remove the `tabs.layout` config key, its resolution entry, and the "Tab layout" settings row. `props.verticalTabsWidth` disappears from `SessionFrame` and `routes/session/index.tsx`, including the `contentWidth` and sidebar-enabled expressions that read it.

**Test scenarios.**
- `session-tabs-status.test.tsx`: the orientation loop collapses to a single horizontal run; row and background assertions keep their horizontal expectations and drop the vertical index offsets.
- `layout.test.ts`: the vertical-rail helper assertions are replaced by assertions for whatever constant the horizontal strip keeps.
- `app-lifecycle.test.tsx`: the auto-rename/tab-rail block is reworked so the strip updates horizontally; fixtures drop `tabs: { layout: "vertical" }`.
- `config-v2.test.tsx`: a document with `tabs: { mode, layout, indicators }` decodes without `layout`, and the settings-row assertions drop the layout row.

**Verification.** Nothing imports the deleted rail module; a wide terminal renders tabs above the transcript with no left rail; no config key or setting offers a vertical layout.

---

### U5. Quiet the tab strip

**Goal.** A titles-only strip: muted inactive titles, active marked by an underline, a small running indicator where the status cell sits, and none of the pulse/glow/shimmer/marquee theater.

**Requirements.** R7, R8, R9

**Files.**
- `packages/tui/src/component/session-tabs.tsx`
- `packages/tui/src/component/spinner.tsx`
- `packages/tui/src/component/tab-pulse.tsx` (usage removed from the strip; file retained)
- `packages/tui/test/component/session-tabs-status.test.tsx`
- `packages/tui/test/component/session-tabs-mouse.test.tsx`
- `packages/tui/test/component/session-tabs-marquee.test.tsx`
- `packages/tui/test/component/tab-pulse.test.tsx`
- `packages/tui/test/render-budget.test.tsx`

**Approach.** Replace the `TabIndicator` status cell with a single-cell indicator: a small spinner frame while running, the existing attention glyphs (`!` for permission, `?` for question) when attention is set, and a muted unread marker otherwise; the `numbers` indicator mode goes with the numbered cells (the config key `tabs.indicators` stays only if "status" remains meaningful — otherwise remove it and its settings row in this unit). Render the title in muted text, brightening to base when the tab is active, hovered, or unread, and draw a one-cell-high underline beneath the active tab in place of the removed sweep. Drop the `TabPulse` renderable, the `title_shimmer` wrapper, the marquee hover cycle, and the number-ignition animation from this component; keep adaptive width fitting, drag reorder, close affordances, and the context menu exactly as they are. Colour choices must use semantic theme tokens (`text.muted`, `text.base`, `text.attention`, `text.feedback.*`, `text.activity`, `border.base`) per the theme rule; if an underline role is missing, extend the theme rather than borrowing a token. Indicator animation must respect `animations: false` by rendering a static glyph.

**Patterns to follow.** The existing `Spinner` component's static fallback (`⋯`) and its `flexShrink` comment; the transcript's muted-hover conventions.

**Test scenarios.**
- `session-tabs-status.test.tsx`: waiting for a tab row now expects the title at its new column with no number cell; the running case shows a spinner frame in the indicator cell; the attention cases show `!` and `?`; the unread case shows the muted marker; the active tab's row carries the underline span; no span in the strip carries a pulse colour.
- `render-budget.test.tsx`: running with `animations: false` still produces zero passes; running with tabs on stays within the existing ≤66 passes per 2 s budget (expect a lower number; tighten the assertion if the new count is stable).
- `session-tabs-mouse.test.tsx`: absolute-column click targets are recomputed for the narrower rows and still select and close the intended tab.
- `session-tabs-marquee.test.tsx`: deleted if the marquee helper loses its only consumer; otherwise retain the helper's own unit coverage.
- `tab-pulse.test.tsx`: retains coverage only if `retry-provider` still uses the renderable.

**Verification.** Screenshots of the horizontal strip with one running tab, three idle tabs, and one unread tab show titles only, an underline under the active tab, and a single-cell indicator; `animations: false` renders a frozen frame.

---

### U6. Align the live indicator with the transcript

**Goal.** The "Working" line starts at the transcript's left column.

**Requirements.** R10

**Files.**
- `packages/tui/src/component/progress/live-line.tsx`
- `packages/tui/src/routes/session/index.tsx`
- `packages/tui/test/cli/tui/live-line.test.tsx`

**Approach.** The transcript rows live inside a box padded by `dimensions().width < 44 ? 1 : 2` (`routes/session/index.tsx`) and add no per-row padding; the live line sits outside the scrollbox in the same padded column but adds its own `paddingLeft={1}`. Remove that padding so the indicator aligns with row text. Do not extract a shared gutter constant for its own sake — the gutter is a single inline expression and the existing search-hit gutter (`paddingLeft={hit() ? 1 : 0}`) stays the only per-row inset.

**Test scenarios.**
- `live-line.test.tsx`: the rendered line starts at the container's first column at the wide gutter; the narrow-gutter case that wraps the component in `paddingLeft={2} paddingRight={2}` is re-derived for the new width budget, including the `showMeta` fit decision at the boundary width.
- Alignment integration: render the session route with a running session and assert the live line's first non-space column equals the first non-space column of the transcript's last assistant row.

**Verification.** With a running session, the pulse glyph sits directly above the first character of transcript content.

---

### U7. In-house spinner, vendored spinner removed

**Goal.** One spinner implementation owned by the TUI, no `opentui-spinner`.

**Requirements.** R11, R14

**Files.**
- `packages/tui/src/component/spinner.tsx`
- `packages/tui/src/component/spinner-frames.ts`
- `packages/tui/src/component/register-spinner.ts` (delete)
- `packages/tui/src/ui/spinner.ts` (delete)
- `packages/tui/src/app.tsx`
- `packages/tui/src/component/session-tabs.tsx`
- `packages/tui/src/routes/session/index.tsx`
- `packages/cli/src/ui/timeline.tsx`
- `packages/tui/package.json`
- `packages/cli/dev/tui.ts`
- `packages/tui/test/render-budget.test.tsx`

**Approach.** Move frame advancement into the `Spinner` component with its own timer (80–120 ms cadence, matching the current budget) and delete the registered intrinsic in favour of plain text frames, so `component/spinner.tsx` and `component/session-tabs.tsx` no longer call `registerSupercodeSpinner()`. Replace the two intrinsic sites (`component/spinner.tsx`, `component/session-tabs.tsx`, and the spinner inside `routes/session/index.tsx`'s compaction row) with the component. Update the CLI timeline to the same component, drop `opentui-spinner` from the TUI package, the root catalog, `bun.lock`, and the CLI dev `noExternal` list, and delete the unused `ui/spinner.ts` knight-rider module and its package export entry. Frame glyphs stay ASCII-or-better and keep the current first frame stable so existing assertions that reference `SPINNER_FRAMES[0]` remain meaningful.

**Test scenarios.**
- `render-budget.test.tsx`: unchanged budgets hold after the swap (idle zero passes, running-with-animations-off zero passes, running-with-tabs-off within budget).
- Spinner component: with animations off the component renders a single static glyph and schedules no timer; with animations on it advances frames and cleans up its timer on unmount.
- Frame stability: the first frame is deterministic and the glyph set is single-width (no frame changes the cell width, so a spinner never shifts its neighbour).

**Verification.** `grep -r "opentui-spinner"` returns nothing; the compaction row, dialogs, and the tab indicator all animate; `bun run check` passes for `packages/tui` and `packages/cli`.

---

### U8. Cost renders only when it is knowable

**Goal.** No `$0.00` for a provider that declares no prices.

**Requirements.** R12

**Files.**
- `packages/tui/src/context/local.tsx`
- `packages/tui/src/component/prompt/index.tsx`
- `packages/tui/src/routes/session/live.tsx`
- `packages/tui/src/component/progress/live-line.tsx`
- `packages/tui/src/component/prompt/status.ts`
- `packages/tui/src/util/model-price.ts` (new)
- `packages/tui/test/prompt/status.test.ts`
- `packages/tui/test/cli/tui/live-line.test.tsx`

**Approach.** Add one helper that answers "does this model declare prices" from a resolved `Model.Info` (`cost.length === 0` means unpriced; an all-zero array means free) and use it in both consumers. In `context/local.tsx`, `parsed()` already resolves the model `Info`; extend what it exposes so the prompt can gate without a second lookup. In `routes/session/live.tsx`, resolve the session's model ref (falling back to the location's default when the session has none) and pass `undefined` to `LiveLine` when unpriced. Keep `liveMeta`'s existing `undefined`-omits contract, and make the prompt status path use the same gate rather than relying on the falsy check so the two surfaces cannot disagree. Do not change `data.session.cost` in the client — the accumulated number is correct; only its display is gated.

**Test scenarios.**
- `status.test.ts`: cost appears when the number is positive and the model is priced; the same spans omit cost when the model is unpriced even though the accumulated value is `0`; a genuinely free model (priced, all-zero rates) also omits the segment.
- `live-line.test.tsx`: replace the `$0.00` expectations with "no money segment at any width" for the unpriced case, and add a priced case that still renders `$1.23` and still drops it first on narrow widths.
- Helper unit coverage: empty cost array, all-zero array, single tier, and tiered pricing all classify as expected.

**Verification.** A Varco session shows no money on the status line or the live line; a session on a priced provider shows the accumulated cost; `/status` output is unchanged.

---

### U9. F1 help lists every leader command

**Goal.** A user can discover `ctrl+x t` without asking.

**Requirements.** R13

**Files.**
- `packages/tui/src/context/keymap.tsx`
- `packages/tui/src/ui/dialog-help.tsx`
- `packages/tui/src/util/shortcuts.ts`
- `packages/tui/test/component/brand.test.tsx`
- `packages/tui/test/component/help-keys.test.tsx` (new)

**Approach.** Extend the shortcut lookup with a leader-filtered accessor that returns the formatted keys of bindings whose first stroke's token name is `leader` — the token name survives a remapped leader key, unlike matching on `"ctrl+x"`. In `dialog-help.tsx`, add a keys section that walks the reachable commands, keeps those with a leader binding, and renders `key` plus the command's title, grouped by the command's group and sorted stably. `helpSections` takes the commands alongside the lookup so the pure function stays testable. Keep the existing shortcuts and prompt-section rows; the keys section is additive and scrolls inside the dialog's existing height cap.

**Test scenarios.**
- `help-keys.test.tsx`: with a stub lookup and command list covering `terminal.toggle`, `session.timeline`, and `model.list`, the rendered section lists each command's key and title; a command with a non-leader binding is excluded; a command with both leader and non-leader bindings renders only the leader one.
- Remapped leader: a lookup whose leader format is not `ctrl+x` still lists the same commands.
- Drift guard: every command id in `config/keybind.ts` bound with `<leader>` in its default appears in the keys section when registered — a test that fails when a new leader binding is added without surfacing in help.
- `brand.test.tsx`: `helpSections` contract with the new parameter; empty lookups still yield the non-keys sections.

**Verification.** F1 on a live session lists the terminal, timeline, model and other leader commands with their keys; the list matches `config/keybind.ts` defaults.

---

### U10. Update the docs that name removed surfaces

**Goal.** The repo does not document a sidebar, a hint line, a vertical tab layout, or a `$0.00` cost contract.

**Requirements.** R15

**Files.**
- `README.md`
- `docs/settings.md`
- `docs/cheatsheet.md`
- `docs/workflows.md`
- `docs/tui-interfaces.md`

**Approach.** Remove or replace every reference to the session sidebar, the `session.sidebar` key, `ctrl+x b`, the vertical tab layout, and the hint line; update the status-line table's cost row to state the priced-only rule; record this pass in `docs/tui-interfaces.md` under the cut list, moving "hint lines" and "status chrome" from next candidates to cut, and noting the sidebar and vertical rail removals plus the new tab vocabulary (titles-only, underline for active). Add a line pointing at `END-1087` for the split-pane code explorer so the next reader knows where that ambition lives.

**Test expectation.** none — documentation only.

**Verification.** `grep -rn "sidebar\|ctrl+x b\|Tab layout" README.md docs/*.md` returns only intentional mentions (the acceptance/docs for this plan and the `END-1087` follow-up note).

---

## System-Wide Impact

- `packages/plugin/src/tui/context.ts` is the public plugin surface. Removing `sidebar.content` and `sidebar.footer` is a documented-API change; builtins and any typed consumer must move in the same commit (D4). External runtime plugins claiming those paths degrade to suppressed rather than crashing.
- `packages/cli` is touched twice: the v1 config migration stops emitting `session.sidebar`, and the CLI timeline adopts the new spinner. Both need `packages/cli` tests.
- Test fixtures across `packages/tui/test` pass `session.sidebar` and `tabs.layout`; after the schema change those become type errors, so the removals and the fixture edits are one commit.
- The render budget is a cross-cutting gate: removing the tab sweep lowers repaint counts while the new in-house spinner changes them again. The budget test is the arbiter.
- Behaviour that changes for the user: wide terminals lose the right-hand pane and gain a wider transcript; tabs lose numbering and motion; copy stops confirming; unpriced sessions show no money.

## Risks

- **Uncommitted sidebar work in the tree.** `feature-plugins/sidebar/{context,footer}.tsx` are modified and `session.tsx` is untracked. The user confirmed full removal, so this work is discarded; commit the removal as one change so the deletion is legible in history rather than silently rolled into another edit.
- **Keybind tombstone omission.** Deleting `session.sidebar.toggle` outright breaks saved configs with `Unrecognized keybind`. Mitigated by D2 and pinned by a test.
- **Tab strip restyle breaking interaction.** Drag-reorder, hover close, middle-click close, and the context menu are position-dependent; narrowing rows shifts absolute columns. Mitigated by recomputing and re-verifying the mouse tests, not by loosening them.
- **Spinner frame cadence.** A cheaper animation driver can still blow the render budget; the existing budget test fails loudly if it does, and `animations: false` must stay strictly static.
- **Help sheet length.** Enumerating ~55 leader commands makes the dialog long; it scrolls and is height-capped already, but the section order matters — keys should not push the orientation rows out of the first screen.
- **Cost gate hiding real spend.** If the gate is wrong, a user with priced models sees no money. The priced path must be covered by a test with a priced model, not only by the unpriced case.

## Deferred Implementation Notes

- The exact helper name, file, and signature for the price check are open; the plan fixes the rule and the call sites, not the symbol.
- Whether `tabs.indicators` survives: if "status" is the only remaining mode, the key and its settings row are removed in U5 rather than kept as a one-value choice.
- Whether `TabPulse` and the marquee helper are deleted or retained depends on their remaining consumers after U5; the plan defers that to implementation.
- The spinner's frame set and interval are implementation choices constrained by R9/R11 and the budget test.
- The final shape of the tab underline (a one-row border vs. a styled span) depends on what `@opentui/solid` renders cleanly inside a fixed-height strip.

## Verification

- `packages/tui`: `bun typecheck && bun test`.
- `packages/plugin` and `packages/cli`: `bun test` (slot map and migration changes).
- Repository root: `bun run check`.
- Manual: run the TUI with `bun run dev` and confirm — status line is the last row of the prompt block; no sidebar at any width; tabs are titles-only with an underline and a single-cell indicator; the Working line aligns with transcript text; no copy notice on a successful copy; cost absent on a Varco session; F1 lists `ctrl+x t`, `ctrl+x g`, `ctrl+x m`, and the rest of the leader commands; a failing MCP server still toasts.
