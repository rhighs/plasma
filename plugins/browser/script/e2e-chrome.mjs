// End-to-end check against a real (headless, throwaway-profile) Chrome:
// loads the packed extension, pairs it with a live bridge, and round-trips a status request.
//
// Usage: bun run script/e2e-chrome.mjs
// Requires: Google Chrome installed; port free (default 47389, override with E2E_PORT).

import { spawn } from "node:child_process"
import { mkdtemp, readFile, rm } from "node:fs/promises"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { fileURLToPath } from "node:url"
import { createBridge } from "../src/bridge.ts"

const CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
const PORT = Number(process.env.E2E_PORT ?? 47389)
const EXTENSION_DIR = fileURLToPath(new URL("../extension", import.meta.url))
const EXTENSION_ID = "moobnapcoklddmjmhbgpmpibpmjfimdd"

const log = (...args) => console.log("[e2e]", ...args)

async function waitFor(fn, { timeoutMs = 20_000, intervalMs = 200, label = "condition" } = {}) {
  const started = Date.now()
  for (;;) {
    const value = await fn().catch(() => undefined)
    if (value) return value
    if (Date.now() - started > timeoutMs) throw new Error(`timed out waiting for ${label}`)
    await new Promise((resolve) => setTimeout(resolve, intervalMs))
  }
}

class Cdp {
  constructor(socket) {
    this.socket = socket
    this.nextId = 1
    this.pending = new Map()
    socket.addEventListener("message", (event) => {
      let message
      try {
        message = JSON.parse(String(event.data))
      } catch {
        return
      }
      if (!message.id || !this.pending.has(message.id)) return
      const { resolve, reject } = this.pending.get(message.id)
      this.pending.delete(message.id)
      if (message.error) reject(new Error(`${message.error.code}: ${message.error.message}`))
      else resolve(message.result)
    })
  }

  static async connect(url) {
    const socket = new WebSocket(url)
    const cdp = new Cdp(socket)
    await new Promise((resolve, reject) => {
      socket.addEventListener("open", () => resolve(), { once: true })
      socket.addEventListener("error", () => reject(new Error("cdp connect failed")), { once: true })
    })
    return cdp
  }

  send(method, params = {}, sessionId) {
    const id = this.nextId++
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject })
      this.socket.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }))
    })
  }

  close() {
    try {
      this.socket.close()
    } catch {
      // already closed
    }
  }
}

const profile = await mkdtemp(join(tmpdir(), "scb-e2e-"))
const bridge = createBridge({
  port: PORT,
  extensionOrigin: `chrome-extension://${EXTENSION_ID}`,
  log: (message) => log("bridge:", message),
})
await bridge.start()
log(`bridge listening on 127.0.0.1:${bridge.port}`)

const chrome = spawn(
  CHROME,
  [
    "--headless=new",
    `--user-data-dir=${profile}`,
    "--remote-debugging-port=0",
    "--no-first-run",
    "--no-default-browser-check",
    "about:blank",
  ],
  { stdio: ["ignore", "ignore", "pipe"] },
)
chrome.stderr.on("data", (chunk) => {
  const line = String(chunk).trim()
  if (line) log("chrome:", line)
})

let cdp
try {
  const portFile = join(profile, "DevToolsActivePort")
  const raw = await waitFor(() => readFile(portFile, "utf8"), { label: "DevToolsActivePort" })
  const debugPort = raw.split("\n")[0]
  const version = await (await fetch(`http://127.0.0.1:${debugPort}/json/version`)).json()
  cdp = await Cdp.connect(version.webSocketDebuggerUrl)
  log(`chrome ${version.Browser}, debug port ${debugPort}`)

  const loaded = await cdp.send("Extensions.loadUnpacked", { path: EXTENSION_DIR })
  log(`loaded extension ${loaded.id}`)
  if (loaded.id !== EXTENSION_ID) throw new Error(`extension id mismatch: ${loaded.id} != ${EXTENSION_ID}`)

  // Open the popup page; its status request wakes the service worker, which connects.
  const popupUrl = `chrome-extension://${EXTENSION_ID}/popup.html`
  const { targetId } = await cdp.send("Target.createTarget", { url: popupUrl })
  const { sessionId } = await cdp.send("Target.attachToTarget", { targetId, flatten: true })
  await waitFor(
    async () =>
      (await cdp.send("Runtime.evaluate", { expression: "document.readyState", returnByValue: true }, sessionId)).result
        .value === "complete",
    { label: "popup load" },
  )

  const pairing = bridge.pair()
  log(`pairing code ${pairing.code}`)
  if (bridge.port !== 47389) {
    // Point the extension at this run's bridge port (default is 47389).
    await cdp.send(
      "Runtime.evaluate",
      { expression: `chrome.storage.local.set({ port: ${bridge.port} })`, awaitPromise: true, returnByValue: true },
      sessionId,
    )
    await cdp.send(
      "Runtime.evaluate",
      { expression: `chrome.runtime.sendMessage({ type: "reconnect" })`, awaitPromise: true, returnByValue: true },
      sessionId,
    )
  }
  const response = await cdp.send(
    "Runtime.evaluate",
    {
      expression: `chrome.runtime.sendMessage({ type: "pair", code: "${pairing.code}" })`,
      awaitPromise: true,
      returnByValue: true,
    },
    sessionId,
  )
  log("popup pair response:", JSON.stringify(response.result?.value))

  await waitFor(() => Promise.resolve(bridge.paired && bridge.connected), { label: "paired connection" })
  log("bridge reports paired + connected")

  const status = await bridge.request("status")
  log("extension status:", JSON.stringify(status))

  // M2a path: open a tab, group it, snapshot, move the pointer to a ref, read text.
  const tab = await bridge.request("tabs.open", { url: "example.com" })
  log("opened tab:", JSON.stringify(tab))
  if (typeof tab.groupId !== "number") throw new Error(`tab was not grouped (groupId=${tab.groupId})`)

  const snapshot = await bridge.request("page.snapshot", { tabId: tab.id })
  log(`snapshot: ${snapshot.elements.length} element(s)`)
  const link = snapshot.elements.find((element) => element.tag === "a")
  if (!link) throw new Error("no link found on example.com")

  const moved = await bridge.request("page.pointer", { tabId: tab.id, ref: link.ref })
  log("pointer:", JSON.stringify(moved))
  if (typeof moved.x !== "number" || typeof moved.y !== "number") throw new Error("pointer returned no coordinates")

  const page = await bridge.request("page.text", { tabId: tab.id })
  log(`page text: ${String(page.text).slice(0, 60).replaceAll("\n", " ")}…`)

  console.log("\nE2E OK")
} finally {
  cdp?.close()
  chrome.kill("SIGKILL")
  await bridge.stop()
  await rm(profile, { recursive: true, force: true })
}
