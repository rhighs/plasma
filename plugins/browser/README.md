# @supercode/browser

Native Supercode plugin + Chrome extension that let the agent drive the user's **real** Chrome
profile — their tabs, logins and sessions — instead of a fresh automation browser.

Lives in the Supercode monorepo at `plugins/browser` and is symlinked into
`~/.config/supercode/plugins/browser` like the other first-party plugins.

Status: M2 in progress. Connection management (pairing, auth, heartbeat, reconnect) and the core
loop — `tabs`, `open`, `group`, `snapshot`, `pointer` (move/click/type), `text`, `navigate` — run
against real Chrome. `press`, `scroll`, `wait`, `close`, consent forms and the
permission surface arrive in later milestones; see `docs/plan.md` for the full architecture and
roadmap.

## Layout

```
server.ts            plugin entry (Supercode loads this)
src/config.ts        plugin id, bridge port, pinned extension origin, owner record path
src/discovery.ts     owner record: which location holds the bridge port (port, control token, pid, location)
src/channel.ts       owner/proxy channel: bind or adopt the bridge, forward calls, take over on demand
src/bridge.ts        loopback WebSocket bridge: origin check, token auth, pairing, requests, heartbeat, control RPC
src/tools.ts         the `browser` tool (status, pair, tabs, open, group, snapshot, pointer, text, navigate)
src/plugin.ts        setup(): storage, channel lifecycle, tool registration
extension/           MV3 Chrome extension (service worker relay + popup)
test/                bun tests (bridge protocol, owner record, channel owner/proxy, plugin wiring)
script/e2e-chrome.mjs  real-Chrome end-to-end check (headless, throwaway profile)
docs/plan.md         full research + architecture + milestones
```

## Install (this machine)

```sh
# from the supercode repo root
bun install
ln -sfn "$PWD/plugins/browser" ~/.config/supercode/plugins/browser
```

Supercode discovers plugins from `~/.config/supercode/plugins/*` (directories or symlinks) and
hot-reloads them when their files change.

Then load the extension in Chrome:

1. `chrome://extensions` → enable **Developer mode**
2. **Load unpacked** → pick `extension/`
3. The extension ID is pinned by `extension/key.pem`'s public key: `moobnapcoklddmjmhbgpmpibpmjfimdd`
   (the private key is gitignored; only needed if we ever package a CRX)
4. After pulling extension changes, click **Reload** on the extension in `chrome://extensions`; Chrome
   does not re-read unpacked files. A stale build is reported by `status` and by `text`, `navigate`
   and selector `pointer` failures, which carry the reload hint.

## Pairing flow

1. In Supercode, call the `browser` tool with `operation: "pair"` — it prints a 6-digit code
   (valid 5 min) and the plugin keeps it in memory.
2. Open the extension popup in Chrome and enter the code → **Pair**.
3. The extension receives a durable token, stores it in `chrome.storage.local`, and authenticates
   on every future connection. `browser` `status` then shows `extension: connected`, `paired: yes`.

Security: the bridge binds `127.0.0.1` only, checks the exact `chrome-extension://<id>` origin on
the upgrade, and requires the token in the first WebSocket message. The token stops web pages and
other local processes from driving the browser; same-user malware can still read it. The owner
record carries a second token for the sibling control RPC: the file is mode 600, and the RPC
accepts only bearer-token requests over loopback.

## Dev loop

```sh
cd plugins/browser
bun test                 # bridge + plugin tests, no Chrome needed
bun run e2e:chrome       # headless real-Chrome end-to-end (loads the extension, pairs, status)
bun run typecheck        # tsgo --noEmit
```

Formatting and linting are Biome, scoped to `plugins/**` from the repo-root config:

```sh
bun run check:plugins    # from the supercode repo root
bun run fix:plugins      # write formatting and safe fixes
```

The Supercode server reads the owner record and drives the same bridge for the GUI browser pane
(`/api/session/:sessionID/browser/*`: page list, navigate, screenshot), gated by the `browser` permission and
session tab ownership. The extension's `page.screenshot` capability backs it; a build without it is reported stale.

Bridge port defaults to 47389 (`SUPERCODE_BROWSER_PORT` overrides; `0` = ephemeral, used by tests).
`SUPERCODE_BROWSER_STATE_FILE` overrides the owner record path (used by tests).

One bridge per machine: a supercode daemon loads the plugin once per location (project), so several
instances in one process want the port. The first to bind becomes the owner and writes an owner
record (`~/.local/share/supercode/browser-bridge-owner.json`, mode 600) with a per-instance control
token; every other location adopts the record and forwards `status`, `pair` and page requests to
the owner over a loopback control RPC on the same port. When the owner goes away (location reload,
crash, daemon restart), the next call from a forwarding location takes the bridge over. `status`
shows which mode the location is in.
