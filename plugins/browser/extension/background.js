// Supercode Browser Bridge — MV3 service worker.
// M1: connect/pair/status. M2a: tab groups + visible pointer with real CDP input.

const DEFAULT_PORT = 47389
const RECONNECT_ALARM = "supercode-browser-reconnect"
const GROUP_TITLE = "Supercode"
const REF_PATTERN = /^e\d{1,4}$/

let socket = null
let pendingPairCode = null
let reconnectDelay = 1000
let connecting = false
let lastAgentTabId = null
let status = { phase: "idle", paired: false, connected: false, error: null, bridgePort: DEFAULT_PORT }

const attached = new Set()
const injected = new Map()

const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

async function settings() {
  const stored = await chrome.storage.local.get(["port", "token"])
  const port = typeof stored.port === "number" && stored.port > 0 && stored.port < 65536 ? stored.port : DEFAULT_PORT
  const token = typeof stored.token === "string" && stored.token.length > 0 ? stored.token : null
  return { port, token }
}

function publish(patch) {
  status = { ...status, ...patch }
}

function send(payload) {
  if (socket && socket.readyState === WebSocket.OPEN) {
    socket.send(JSON.stringify(payload))
    return true
  }
  return false
}

function hello() {
  send({ t: "hello", version: chrome.runtime.getManifest().version, browser: navigator.userAgent })
}

// --- bridge connection -----------------------------------------------------

async function connect() {
  if (connecting) return
  if (socket && (socket.readyState === WebSocket.OPEN || socket.readyState === WebSocket.CONNECTING)) return
  connecting = true
  try {
    await openSocket()
  } finally {
    connecting = false
  }
}

async function openSocket() {
  const { port, token } = await settings()
  publish({ bridgePort: port, phase: "connecting", error: null, paired: Boolean(token) })

  let ws
  try {
    ws = new WebSocket(`ws://127.0.0.1:${port}/ws`)
  } catch (error) {
    publish({ phase: "error", connected: false, error: String(error) })
    return
  }
  socket = ws

  ws.onopen = () => {
    reconnectDelay = 1000
    publish({ connected: true, phase: token ? "connected" : "unpaired", error: null })
    if (pendingPairCode) {
      const code = pendingPairCode
      pendingPairCode = null
      send({ t: "pair", code })
      return
    }
    if (token) send({ t: "auth", token })
  }

  ws.onmessage = async (event) => {
    let message
    try {
      message = JSON.parse(event.data)
    } catch {
      return
    }
    switch (message.t) {
      case "ping":
        send({ t: "pong" })
        return
      case "pong":
        return
      case "auth-ok":
        publish({ paired: true, phase: "connected", error: null })
        hello()
        return
      case "pair-ok":
        await chrome.storage.local.set({ token: message.token })
        publish({ paired: true, phase: "connected", error: null })
        hello()
        return
      case "auth-fail":
        publish({ phase: "error", connected: false, paired: false, error: message.reason ?? "authentication failed" })
        return
      case "req": {
        try {
          const result = await handleRequest(message.method, message.params)
          send({ t: "res", id: message.id, ok: true, result })
        } catch (error) {
          send({ t: "res", id: message.id, ok: false, error: error instanceof Error ? error.message : String(error) })
        }
        return
      }
      default:
        return
    }
  }

  ws.onclose = () => {
    if (socket !== ws) return
    socket = null
    publish({ connected: false, phase: status.paired ? "unpaired" : "error" })
    scheduleReconnect()
  }

  ws.onerror = () => {
    if (socket !== ws) return
    publish({ error: "bridge unreachable — is Supercode running with the browser plugin?" })
  }
}

function scheduleReconnect() {
  setTimeout(() => {
    void connect()
  }, reconnectDelay)
  reconnectDelay = Math.min(reconnectDelay * 2, 30_000)
}

async function pair(code) {
  const trimmed = String(code ?? "").trim()
  if (!trimmed) throw new Error("pairing code is required")
  if (socket && socket.readyState === WebSocket.OPEN) {
    send({ t: "pair", code: trimmed })
    return
  }
  pendingPairCode = trimmed
  await connect()
}

// --- tabs and groups -------------------------------------------------------

async function resolveTab(tabId) {
  if (typeof tabId === "number") {
    const tab = await chrome.tabs.get(tabId).catch(() => null)
    if (!tab) throw new Error(`tab ${tabId} not found`)
    return tab
  }
  if (lastAgentTabId !== null) {
    const tab = await chrome.tabs.get(lastAgentTabId).catch(() => null)
    if (tab) return tab
    lastAgentTabId = null
  }
  const [active] = await chrome.tabs.query({ active: true, lastFocusedWindow: true })
  if (!active) throw new Error("no active tab to act on")
  return active
}

async function ensureGroup(windowId, tabId) {
  const groups = await chrome.tabGroups.query({ windowId })
  const existing = groups.find((group) => group.title === GROUP_TITLE)
  if (existing) {
    await chrome.tabs.group({ tabIds: [tabId], groupId: existing.id })
    return existing.id
  }
  const groupId = await chrome.tabs.group({ tabIds: [tabId], createProperties: { windowId } })
  await chrome.tabGroups.update(groupId, { title: GROUP_TITLE, color: "yellow", collapsed: false })
  return groupId
}

// --- CDP helpers -----------------------------------------------------------

async function ensureAttached(tabId) {
  if (attached.has(tabId)) return
  try {
    await chrome.debugger.attach({ tabId }, "1.3")
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    if (!message.includes("Another debugger is already attached")) {
      throw new Error(`cannot attach to tab ${tabId}: ${message}`)
    }
  }
  attached.add(tabId)
}

chrome.debugger.onDetach.addListener((source) => {
  if (typeof source.tabId === "number") attached.delete(source.tabId)
})
chrome.tabs.onRemoved.addListener((tabId) => attached.delete(tabId))

function cdp(tabId, method, params = {}) {
  return chrome.debugger.sendCommand({ tabId }, method, params)
}

async function waitForLoad(tabId, timeoutMs = 8000) {
  const tab = await chrome.tabs.get(tabId).catch(() => null)
  if (tab?.status === "complete") return true
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      chrome.tabs.onUpdated.removeListener(listener)
      resolve(false)
    }, timeoutMs)
    const listener = (id, info) => {
      if (id !== tabId || info.status !== "complete") return
      clearTimeout(timer)
      chrome.tabs.onUpdated.removeListener(listener)
      resolve(true)
    }
    chrome.tabs.onUpdated.addListener(listener)
  })
}

async function evaluate(tabId, expression, awaitPromise = false) {
  const result = await cdp(tabId, "Runtime.evaluate", { expression, awaitPromise, returnByValue: true })
  if (result.exceptionDetails) {
    const detail = result.exceptionDetails
    throw new Error(detail.exception?.description ?? detail.text ?? "page evaluation failed")
  }
  return result.result?.value
}

async function injectedScript(name) {
  if (!injected.has(name)) {
    const response = await fetch(chrome.runtime.getURL(`injected/${name}.js`))
    injected.set(name, await response.text())
  }
  return injected.get(name)
}

async function runInPage(tabId, name) {
  return evaluate(tabId, await injectedScript(name))
}

// --- page operations -------------------------------------------------------

async function pointer(params) {
  const tab = await resolveTab(params?.tabId)
  const tabId = tab.id
  await ensureAttached(tabId)
  const point = await resolvePoint(tabId, params)

  await runInPage(tabId, "cursor")
  await evaluate(
    tabId,
    `window.__supercodeCursor && window.__supercodeCursor.move(${point.x}, ${point.y}, ${JSON.stringify(point.label ?? "")})`,
  )
  await delay(460)
  await cdp(tabId, "Input.dispatchMouseEvent", { type: "mouseMoved", x: point.x, y: point.y })

  let clicked = false
  if (params?.click) {
    await evaluate(tabId, `window.__supercodeCursor && window.__supercodeCursor.ripple(${point.x}, ${point.y})`)
    await cdp(tabId, "Input.dispatchMouseEvent", {
      type: "mousePressed",
      x: point.x,
      y: point.y,
      button: "left",
      clickCount: 1,
    })
    await delay(40)
    await cdp(tabId, "Input.dispatchMouseEvent", {
      type: "mouseReleased",
      x: point.x,
      y: point.y,
      button: "left",
      clickCount: 1,
    })
    clicked = true
    await delay(250)
    await waitForLoad(tabId)
  }

  if (typeof params?.text === "string" && params.text.length > 0) {
    await cdp(tabId, "Input.insertText", { text: params.text })
  }

  return { tabId, x: point.x, y: point.y, clicked, target: point.label }
}

const cleanLabel = (source) => `String(${source}).split(" ").filter(Boolean).join(" ").slice(0, 60)`

async function resolvePoint(tabId, params) {
  if (typeof params?.x === "number" && typeof params?.y === "number") {
    return { x: Math.round(params.x), y: Math.round(params.y), label: "coordinates" }
  }

  let finder
  if (typeof params?.ref === "string") {
    if (!REF_PATTERN.test(params.ref)) throw new Error("invalid ref — take a fresh snapshot")
    finder = `document.querySelector('[data-supercode-ref="${params.ref}"]')`
  } else if (typeof params?.selector === "string") {
    finder = `document.querySelector(${JSON.stringify(params.selector)})`
  } else {
    throw new Error("pointer needs x/y, a ref from snapshot, or a selector")
  }

  const point = await evaluate(
    tabId,
    `(async () => {
      const el = ${finder}
      if (!el) return null
      el.scrollIntoView({ block: "center", inline: "center" })
      await new Promise((resolve) => setTimeout(resolve, 160))
      const rect = el.getBoundingClientRect()
      return {
        x: Math.round(rect.left + rect.width / 2),
        y: Math.round(rect.top + rect.height / 2),
        label: ${cleanLabel('el.innerText || el.value || el.getAttribute("aria-label") || el.tagName || ""')},
      }
    })()`,
    true,
  )
  if (!point) throw new Error("target not found — take a fresh snapshot")
  return point
}

async function snapshot(params) {
  const tab = await resolveTab(params?.tabId)
  const tabId = tab.id
  await ensureAttached(tabId)
  return runInPage(tabId, "snapshot")
}

// --- request routing -------------------------------------------------------

async function handleRequest(method, params) {
  switch (method) {
    case "status":
      return {
        version: chrome.runtime.getManifest().version,
        browser: navigator.userAgent,
        port: status.bridgePort,
        attached: [...attached],
      }
    case "tabs.list": {
      const tabs = await chrome.tabs.query({})
      return tabs.map((tab) => ({
        id: tab.id,
        windowId: tab.windowId,
        active: tab.active,
        pinned: tab.pinned,
        groupId: tab.groupId,
        title: tab.title,
        url: tab.url,
      }))
    }
    case "tabs.open": {
      const raw = typeof params?.url === "string" && params.url.trim() ? params.url.trim() : "about:blank"
      const url = /^[a-z][a-z0-9+.-]*:/i.test(raw) ? raw : `https://${raw}`
      const tab = await chrome.tabs.create({ url, active: params?.active !== false })
      lastAgentTabId = tab.id ?? null
      if (tab.id !== undefined) await waitForLoad(tab.id)
      let groupId = null
      try {
        groupId = await ensureGroup(tab.windowId, tab.id)
      } catch {
        groupId = null
      }
      return { id: tab.id, windowId: tab.windowId, url: tab.url ?? url, active: tab.active, groupId }
    }
    case "tabs.group": {
      const tab = await resolveTab(params?.tabId)
      const groupId = await ensureGroup(tab.windowId, tab.id)
      return { tabId: tab.id, groupId }
    }
    case "page.snapshot":
      return snapshot(params)
    case "page.pointer":
      return pointer(params)
    case "page.text": {
      const tab = await resolveTab(params?.tabId)
      await waitForLoad(tab.id)
      await ensureAttached(tab.id)
      const text = await evaluate(
        tab.id,
        `(() => { const body = document.body; if (!body) return ""; return String(body.innerText || "").slice(0, 12000) })()`,
      )
      return { title: tab.title ?? "", url: tab.url ?? "", text: text ?? "" }
    }
    case "page.navigate": {
      const tab = await resolveTab(params?.tabId)
      const raw = String(params?.url ?? "").trim()
      if (!raw) throw new Error("navigate needs a url")
      const url = /^[a-z][a-z0-9+.-]*:/i.test(raw) ? raw : `https://${raw}`
      await chrome.tabs.update(tab.id, { url })
      const loaded = await waitForLoad(tab.id)
      return { tabId: tab.id, url, loaded }
    }
    default:
      throw new Error(`unknown method: ${method}`)
  }
}

// --- lifecycle -------------------------------------------------------------

chrome.alarms.create(RECONNECT_ALARM, { periodInMinutes: 0.5 })
chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === RECONNECT_ALARM) void connect()
})
chrome.runtime.onStartup.addListener(() => void connect())
chrome.runtime.onInstalled.addListener(() => void connect())

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (!message || typeof message !== "object") return false
  switch (message.type) {
    case "status":
      if (!socket) void connect()
      sendResponse(status)
      return false
    case "pair":
      pair(message.code)
        .then(() => sendResponse({ ok: true, status }))
        .catch((error) => sendResponse({ ok: false, error: error instanceof Error ? error.message : String(error) }))
      return true
    case "reconnect":
      try {
        socket?.close()
      } catch {
        // already closed
      }
      socket = null
      void connect()
      sendResponse({ ok: true })
      return false
    case "forget":
      chrome.storage.local.remove("token").then(() => {
        publish({ paired: false })
        sendResponse({ ok: true })
      })
      return true
    default:
      return false
  }
})

void connect()
