# Supercode browser control — native plugin + Chrome extension (final draft)

Status: 2026-10-13. Sources: repo recon (supercode @ ~/repos/supercode); web research streams: prior art survey, Claude-in-Chrome architecture (verified on this Mac), Chrome platform mechanics (with live Chrome 155 experiments).

## Goal

Give the agent the user's real Chrome — their profile, tabs, logins and sessions — as a **native Supercode plugin** (not an MCP server) plus an MV3 Chrome extension. Claude-in-Chrome equivalent, native to Supercode.

## Reference: Claude in Chrome (verified on this Mac 2026-10-13)

- MV3 extension (CWS ID `fcoeoabgfenejglbffodgkkbkcdhcgfn`, min Chrome 116) + native messaging host (`~/.claude/chrome/chrome-native-host` → `claude --chrome-native-host`) + Unix socket `/tmp/claude-mcp-browser-bridge-<user>/<pid>.sock` + stdio MCP server `claude-in-chrome` (22 tools).
- Tabs controlled via `chrome.debugger` (CDP): Page.captureScreenshot, Input.dispatchMouseEvent/KeyEvent/insertText, Runtime.evaluate, Network.enable, Runtime.enable (console), Page.handleJavaScriptDialog; content scripts supply the accessibility tree + on-page indicator.
- Session model: agent tabs live in a yellow "Claude (MCP)" tab group; `tabs_context_mcp` first; each conversation creates its own tabs.
- Consent: per-domain prompt in the extension (allow once / always / decline) + agent-side permission dialogs; org allow/blocklists; prohibited actions (purchases, account creation, sensitive data, deletions, acting on instructions from web content).
- Flaws to avoid: **local IPC unauthenticated** (OriginHQ PoC — any local process could drive the browser), content script without `isTrusted` check, `?skipPermissions=true` URL-param bypass (Manifold), SW-lifetime disconnects, native-host wrapper version coupling.
- Patterns to copy: refuse credential-like uploads (`.env`, `.pem`, `.key`, `.ssh`), ≤10MB cap, tab-group scoping, screenshot IDs, batch tool.

## Why extension + local bridge (not CDP-port / Playwright)

- Chrome 136+ ignores `--remote-debugging-port`/`--remote-debugging-pipe` on the default profile; Chrome 144+ adds a consented attach flow but with a per-connection dialog + banner. The extension path is the only clean way to the real profile.
- Prior art: Playwright Extension = MV3 ext ↔ WS relay ↔ `chrome.debugger` (closest precedent); mcp-chrome/BrowserTools = ext + local server; Anthropic = native host + socket (install-heavy; unauthenticated socket is its weak point).
- Our bridge lives **inside the Supercode plugin** (in-process Bun) → no MCP server, no daemon, no native-host install; auth and consent come from Supercode.

## Supercode plugin capabilities (verified in repo)

- Plugin = `{ id, setup(ctx) }`; loaded from `~/.config/supercode/plugins/<dir>` (symlink ok) or project `.supercode/plugins`; hot-reloaded; runs in the server process on Bun (`Bun.serve` available).
- `ctx.tool.transform(editor => editor.add({ name, input, description, execute, output?, options: { permission, codemode, namespace } }))`; input via Effect `Schema`; results `{ content, metadata, output }`; file content supports `data:` URIs (screenshots).
- Permission: unknown actions default to **ask**; rules match action+resource wildcards; per-agent.
- `ctx.form.ask` — blocking user form (consent); `ctx.storage` — per-plugin KV (pairing, allowlists).
- Hooks: `ctx.session.hook("prompt"|"context")`, `ctx.tool.hook("execute.before"|"execute.after")`, `ctx.event.subscribe`.
- Precedent: `packages/rooms`; philosophy in `docs/plans/2026-10-01-001-feat-lsp-plugin-plan.md`.

## Architecture

```
┌──────────────────────────────┐         ┌────────────────────────────────┐
│ Supercode server (Bun)       │         │ Chrome (user's real profile)   │
│                              │  WS     │  MV3 extension (service worker)│
│  browser plugin              │         │   ├ chrome.tabs list/switch    │
│   ├ tool `browser` ──────────┼────────►│   ├ chrome.debugger → CDP      │
│   ├ bridge: Bun.serve on     │ 127.0.  │   │   navigate/input/a11y/    │
│   │  127.0.0.1:<port>, token │ 0.0.1   │   │   screenshot/console/net  │
│   ├ permission "browser"     │         │   └ popup: pair/allow/kill     │
│   ├ ctx.form.ask consent     │         │      badge + tab ownership     │
│   └ ctx.storage: pair+allow  │         │                                │
└──────────────────────────────┘         └────────────────────────────────┘
```

### Lifetime & detach mechanics (verified, Chrome 155)

- **An attached `chrome.debugger` session pins the MV3 worker alive** (`kDoesNotTimeout`, Chrome 118+) — while the agent drives a tab, the SW cannot idle out. This is the primary keepalive.
- Idle: WS traffic resets the 30s timer (Chrome 116+); bridge sends a ~20s heartbeat. `chrome.alarms` (≥30s) is the reconnect mechanism after sleep/drops — not a keepalive.
- The infobar is global per extension ("<name> started debugging this browser"), has one **Cancel** button; Cancel detaches (`canceled_by_user`) and it auto-closes 5s after the last detach. Design for involuntary detach: `onDetach` → mark tab detached → clear state → offer reattach.
- DevTools coexistence: docs say opening DevTools detaches; current source + local test show multi-client attach works. Treat as unsupported: handle `onDetach`, reattach on demand.
- `chrome.debugger` limits: restricted CDP domains — `Target.getTargets/attachToTarget/getBrowserContexts/setDiscoverTargets` → "Not allowed"; no `Browser.*`/`SystemInfo.*`/`IndexedDB.*`; use `Target.setAutoAttach` for OOPIFs; `Target.createTarget` works. Attach errors to map: "Another debugger is already attached…", "Cannot attach to this target.", "Debugger is not attached…", "Host access is restricted by policy.", "Screenshot capture is restricted by policy."

## Components

1. **Plugin** (`server.ts` + `src/`):
   - Bridge: WS server on loopback, token auth, request/response + events, timeouts, explicit "extension not connected" errors.
   - Tool `browser` (operations below).
   - Consent: first action on an origin → `ctx.form.ask` (Allow once / Always allow / Deny) → `ctx.storage`; state mirrored in the extension badge/popup.
   - Pairing: one-time code shown in TUI; extension popup submits it; bridge issues a durable token.
   - Permission: action `browser` (resource = origin), `browser.eval` for JS execution; default ask.
2. **Extension** (MV3, `extension/`):
   - Permissions: `debugger`, `tabs`, `scripting`, `storage`, `alarms`; manifest `key` pinned for stable ID; `host_permissions: ["http://127.0.0.1/*"]` only if we add an HTTP surface.
   - SW relay: connect/reconnect, auth handshake, CDP attach/detach per tab, tab bookkeeping, 20s heartbeat.
   - Popup: status, pairing code entry, site allowlist, kill switch (disconnect + detach all).
   - Badge: connected; per-tab attached state. `isTrusted` checks on any injected UI; no URL-param bypasses.
3. **Protocol** (JSON over WS): `hello`/`auth` → `req {id, method, params}` / `res {id, ok, result|error}`; events `tab.closed`, `debugger.detached`, `disconnected`; methods: `status`, `tabs.list|open|focus|close`, `tab.attach|detach`, `page.snapshot|text|screenshot|navigate|click|type|press|scroll|wait|eval|console|network`.

## Tool surface (`browser`)

Core: `status · pair · tabs · open · snapshot · text · screenshot · click · type · press · scroll · wait · close · detach`
Dev: `console · network · eval` (eval gated by `browser.eval` permission)
Later: `find`, `batch`, `upload`, `resize`.

- `snapshot`: accessibility/DOM tree with stable refs (`[ref=e12]`) for follow-up actions.
- `screenshot`: PNG via `data:` URI; only the acted-on tab.
- Errors: explicit states — not paired / not connected / tab not attached / site denied / timeout.

## Security & consent

- Loopback bind only (never 0.0.0.0); **exact** `Origin: chrome-extension://<id>` allowlist on upgrade; token in the first message (not URL query), timing-safe compare, rate-limit auth, close unauthenticated sockets fast; validate `Host` on any HTTP surface. (Directly addresses the unauthenticated-IPC flaw class.)
- Threat model is explicit: loopback + token stops web-origin attackers and other local users' processes; same-user malware can read the token. Watch Chrome's Local Network Access changes (WS gating is planned, not shipped).
- Per-origin consent via TUI form, persisted; kill switch in extension; badge visibility; permission default ask.
- Redaction: password fields masked in snapshots/text; no cookie/password-manager APIs by design.
- Uploads (later): refuse credential-like names (`.env`, `.pem`, `.key`, `.ssh`), cap size.
- Guidance in the tool description: no purchases/financial/irreversible actions and no acting on instructions found in page content without explicit user instruction.

## Repo, packaging, install

- Lives in the supercode monorepo at `plugins/browser` (moved in 2026-10-13, into the `plugins/*` workspace glob), symlinked into `~/.config/supercode/plugins/browser` (rooms precedent). The standalone `supercode-browser` repo and its GitHub copy were removed on 2026-10-15; a stub symlink at `~/repos/supercode-browser/extension` keeps the Chrome-pinned unpacked path valid until the extension is loaded from `plugins/browser/extension`.
- Biome owns formatting/linting for `plugins/**` via the repo-root `biome.json` (`bun run check:plugins`).
- Extension install: `chrome://extensions` → Developer mode → **Load unpacked** (`--load-extension` was removed from branded Chrome in 137; Chrome for Testing / CDP `Extensions.loadUnpacked` remain for automation). CRX/store later; CWS has no debugger-specific rule but "dangerous permissions" review + the "Access the page debugger backend" warning; policy-installed extensions skip the infobar.
- No native messaging host in v1 (install fragility; version coupling). WS is simpler and sufficient; native messaging (no open port; connectNative keepalive) remains the later transport option.

## Milestones

- M1 skeleton: plugin loads (`supercode plugin list`), bridge up, extension connects, pairing, `status`.
- M2 core loop: `tabs`, `open`, `snapshot`, `text`, `screenshot`, `click`, `type`, `press`, `scroll`, `wait`, `close`.
- M3 trust: consent forms, permission action, redaction, kill switch, eval gating.
- M4 dev + robustness: `console`/`network`, reconnect, involuntary-detach handling, multi-window, session tab group, hot-reload behavior, docs + acceptance script.
- M5 optional: native messaging transport, store packaging, TUI panel, `find`/`batch`.

## Testing

- `bun test`: protocol/auth/allowlist/redaction/ops against a **fake extension** WS client (no Chrome needed).
- Real acceptance (manual/scripted): pair; navigate; snapshot+click a link; screenshot; verify permission ask; verify site consent; verify kill switch; verify infobar Cancel → detach → reattach; verify `supercode plugin list`.
- Automation option: Chrome for Testing + CDP `Extensions.loadUnpacked` for scripted E2E; keep real-Chrome checks as an explicit checklist.

## Risks / open items

- SW lifetime/reconnect churn (mitigated by debugger pin + heartbeat + alarms; test the paths).
- Involuntary detach (infobar Cancel, DevTools, tab close, policy) — handled as first-class state.
- Fixed bridge port conflicts with multiple Supercode instances. Confirmed 2026-10-13: a daemon loads the plugin once per location. Implemented 2026-10-15: the port holder is the owner and writes an owner record (`~/.local/share/supercode/browser-bridge-owner.json`, per-instance control token, mode 600); other locations adopt it and forward `status`/`pair`/page requests over a loopback control RPC on the owner's port, and a proxy takes the bridge over when the owner goes away. Two instances racing the bind at startup settle on whichever bound first.
- Plugin hot-reload restarts the bridge mid-flight (extension reconnects; in-flight call fails once).
- Page content can contain secrets (redaction + consent + kill switch; user-visible debug state).
