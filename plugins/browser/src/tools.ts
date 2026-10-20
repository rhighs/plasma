import type { Plugin } from "@supercode/plugin"
import type { Result } from "@supercode/plugin/promise/tool"
import { Schema } from "effect"
import { isStaleExtension } from "./bridge.ts"
import type { BrowserChannel } from "./channel.ts"

export type PluginState = {
  readonly channel: BrowserChannel
}

const BrowserInput = Schema.Struct({
  operation: Schema.Literals([
    "status",
    "pair",
    "tabs",
    "open",
    "snapshot",
    "pointer",
    "group",
    "text",
    "navigate",
  ]).annotate({
    description:
      "status: bridge/extension state. pair: one-time pairing code. tabs: list open tabs. open: open a URL in a new tab (grouped as Supercode). group: move a tab into the Supercode group. snapshot: list interactive elements with refs. pointer: move the visible cursor to a ref/selector/coordinate, optionally click and type. text: readable page text. navigate: go to a URL in an existing tab.",
  }),
  url: Schema.optionalKey(Schema.String).annotate({
    description: "open: the URL to open; bare domains are prefixed with https://.",
  }),
  tabId: Schema.optionalKey(Schema.Number).annotate({
    description: "snapshot/pointer/group: target tab id; defaults to the agent's last opened tab, then the active tab.",
  }),
  ref: Schema.optionalKey(Schema.String).annotate({
    description: 'pointer: element ref from the latest snapshot, like "e3".',
  }),
  selector: Schema.optionalKey(Schema.String).annotate({ description: "pointer: CSS selector to target." }),
  x: Schema.optionalKey(Schema.Number).annotate({ description: "pointer: viewport x coordinate." }),
  y: Schema.optionalKey(Schema.Number).annotate({ description: "pointer: viewport y coordinate." }),
  click: Schema.optionalKey(Schema.Boolean).annotate({ description: "pointer: dispatch a real click after moving." }),
  text: Schema.optionalKey(Schema.String).annotate({ description: "pointer: type this text after moving/clicking." }),
})

const text = (content: string, metadata: Record<string, unknown>): Result => ({ content, metadata })

const describe = (error: unknown) => (error instanceof Error ? error.message : String(error))

type TabSummary = {
  readonly id?: number
  readonly windowId?: number
  readonly active?: boolean
  readonly groupId?: number
  readonly title?: string
  readonly url?: string
}

type SnapshotElement = {
  readonly ref?: string
  readonly tag?: string
  readonly type?: string
  readonly text?: string
  readonly href?: string
  readonly offscreen?: boolean
}

const statusResult = async (state: PluginState): Promise<Result> => {
  try {
    const status = await state.channel.status()
    const lines: string[] = []
    if (status.mode === "owner") lines.push(`bridge: listening on 127.0.0.1:${status.port}`)
    if (status.mode === "proxy") {
      const owner = status.owner
        ? ` — pid ${status.owner.pid}${status.owner.location ? ` (${status.owner.location})` : ""}`
        : ""
      lines.push(`bridge: owned by another Supercode location${owner} — forwarding`)
    }
    if (status.mode === "unavailable") lines.push(`bridge: unavailable — ${status.error ?? "no bridge owner"}`)
    if (status.mode !== "unavailable" && status.error) lines.push(`error: ${status.error}`)
    lines.push(
      `extension: ${status.connected ? "connected" : "not connected"}${status.mode === "proxy" ? " (owner)" : ""}`,
    )
    lines.push(`paired: ${status.paired ? "yes" : "no"}`)
    if (status.extension?.version) lines.push(`extension version: ${status.extension.version}`)
    const stale = status.connected && isStaleExtension(status.extension)
    if (stale) lines.push("extension is stale — reload Supercode Browser Bridge at chrome://extensions")
    const recent = status.events.slice(-6)
    if (recent.length > 0) lines.push("", "recent activity:", ...recent)
    return text(lines.join("\n"), {
      mode: status.mode,
      port: status.port,
      connected: status.connected,
      paired: status.paired,
      stale,
      ...(status.owner === undefined ? {} : { owner: status.owner }),
      ...(status.error === undefined ? {} : { error: status.error }),
      ...(status.extension === undefined ? {} : { extension: status.extension }),
    })
  } catch (error) {
    return text(`Cannot read the bridge status: ${describe(error)}`, { error: describe(error) })
  }
}

const pairResult = async (state: PluginState): Promise<Result> => {
  try {
    const status = await state.channel.status()
    if (status.mode === "unavailable") {
      const message = status.error ?? "the browser bridge is unavailable"
      return text(`Cannot pair: ${message}`, { error: message })
    }
    const { code, expiresAt } = await state.channel.pair()
    const seconds = Math.max(0, Math.round((expiresAt - Date.now()) / 1000))
    const lines = [
      `Pairing code: ${code} (valid for ${seconds}s)`,
      "",
      "Enter it in the Supercode Browser Bridge extension popup in Chrome.",
    ]
    if (status.connected) lines.push("An extension is already connected; pairing will replace it.")
    if (status.mode === "proxy")
      lines.push("", "The code is validated by the bridge owner in another Supercode location.")
    return text(lines.join("\n"), { code, expiresAt })
  } catch (error) {
    return text(`Cannot pair: ${describe(error)}`, { error: describe(error) })
  }
}

const tabsResult = async (state: PluginState): Promise<Result> => {
  try {
    const tabs = await state.channel.request<TabSummary[]>("tabs.list")
    if (tabs.length === 0) return text("No open tabs.", { tabs: [] })
    const lines = tabs.map((tab) => {
      const mark = tab.active ? "*" : " "
      const group = tab.groupId !== undefined && tab.groupId !== -1 ? ` {group:${tab.groupId}}` : ""
      const title = tab.title ?? "(untitled)"
      const url = tab.url ?? "(url hidden)"
      return `${mark} [${tab.id ?? "?"}]${group} ${title} — ${url}`
    })
    return text(`${tabs.length} tab(s) (* = active):\n${lines.join("\n")}`, { tabs })
  } catch (error) {
    return text(`Cannot list tabs: ${describe(error)}`, { error: describe(error) })
  }
}

const openResult = async (state: PluginState, url: string | undefined): Promise<Result> => {
  try {
    const tab = await state.channel.request<{ id?: number; url?: string; windowId?: number; groupId?: number | null }>(
      "tabs.open",
      { url },
    )
    const group = tab.groupId != null ? ` in group ${tab.groupId}` : ""
    return text(`Opened tab [${tab.id ?? "?"}] ${tab.url ?? url ?? "about:blank"}${group}`, { tab })
  } catch (error) {
    return text(`Cannot open a tab: ${describe(error)}`, { error: describe(error) })
  }
}

const groupResult = async (state: PluginState, tabId: number | undefined): Promise<Result> => {
  try {
    const result = await state.channel.request<{ tabId?: number; groupId?: number }>("tabs.group", { tabId })
    return text(`Tab [${result.tabId ?? "?"}] is now in the Supercode group (${result.groupId ?? "?"})`, { result })
  } catch (error) {
    return text(`Cannot group the tab: ${describe(error)}`, { error: describe(error) })
  }
}

const snapshotResult = async (state: PluginState, tabId: number | undefined): Promise<Result> => {
  try {
    const result = await state.channel.request<{
      title?: string
      url?: string
      elements?: SnapshotElement[]
    }>("page.snapshot", { tabId })
    const elements = result.elements ?? []
    const lines = elements.map((element) => {
      const parts = [`[${element.ref ?? "?"}]`, element.tag ?? "?"]
      if (element.type) parts.push(`(${element.type})`)
      if (element.text) parts.push(`"${element.text}"`)
      if (element.href) parts.push(`— ${element.href}`)
      if (element.offscreen) parts.push("(offscreen)")
      return parts.join(" ")
    })
    return text(
      [`${result.title ?? "(untitled)"} — ${result.url ?? ""}`, `${elements.length} element(s):`, ...lines].join("\n"),
      { ...result },
    )
  } catch (error) {
    return text(`Cannot snapshot the page: ${describe(error)}`, { error: describe(error) })
  }
}

const pointerResult = async (
  state: PluginState,
  input: {
    tabId?: number
    ref?: string
    selector?: string
    x?: number
    y?: number
    click?: boolean
    text?: string
  },
): Promise<Result> => {
  try {
    const result = await state.channel.request<{
      tabId?: number
      x?: number
      y?: number
      clicked?: boolean
      target?: string
    }>("page.pointer", input)
    const action = result.clicked ? "Clicked" : "Moved the pointer to"
    const target = result.target ? ` — ${result.target}` : ""
    return text(`${action} (${result.x}, ${result.y}) on tab [${result.tabId ?? "?"}]${target}`, { result })
  } catch (error) {
    return text(`Cannot move the pointer: ${describe(error)}`, { error: describe(error) })
  }
}

const textResult = async (state: PluginState, tabId: number | undefined): Promise<Result> => {
  try {
    const result = await state.channel.request<{ title?: string; url?: string; text?: string }>("page.text", { tabId })
    const body = (result.text ?? "").trim()
    const clipped = body.length > 6000 ? `${body.slice(0, 6000)}\n…(${body.length - 6000} more characters)` : body
    return text([`${result.title ?? "(untitled)"} — ${result.url ?? ""}`, "", clipped || "(no text)"].join("\n"), {
      title: result.title,
      url: result.url,
      length: body.length,
    })
  } catch (error) {
    return text(`Cannot read the page text: ${describe(error)}`, { error: describe(error) })
  }
}

const navigateResult = async (
  state: PluginState,
  tabId: number | undefined,
  url: string | undefined,
): Promise<Result> => {
  try {
    const result = await state.channel.request<{ tabId?: number; url?: string; loaded?: boolean }>("page.navigate", {
      tabId,
      url,
    })
    const suffix = result.loaded === false ? " (still loading)" : ""
    return text(`Navigated tab [${result.tabId ?? "?"}] to ${result.url ?? url ?? "?"}${suffix}`, { result })
  } catch (error) {
    return text(`Cannot navigate: ${describe(error)}`, { error: describe(error) })
  }
}

const DESCRIPTION = [
  "Control the user's real Chrome browser through the Supercode Browser Bridge extension.",
  'The user sees what the agent does: opened tabs join a yellow "Supercode" tab group, and pointer',
  "operations draw a visible cursor on the page and dispatch real input events.",
  "",
  "Operations:",
  "- status: bridge listening + extension connected/paired, plus recent connection activity.",
  "- pair: one-time code for the extension popup (user types it in Chrome).",
  "- tabs: list open tabs (id, title, url, group, active).",
  "- open: open a URL in a new tab; the tab is added to the Supercode group.",
  "- group: move an existing tab into the Supercode group.",
  "- snapshot: list interactive elements (links, buttons, inputs) with stable refs (e1, e2, …).",
  "- pointer: move the visible cursor to a ref/selector/coordinates; optional click and typed text.",
  "- text: read the page's visible text (capped).",
  "- navigate: load a URL in an existing tab and wait for it to settle.",
  "",
  "The bridge is shared per machine: one Supercode location owns it; other locations forward through it and `status` says so.",
  "",
  "Calls are governed by the `browser` permission action: allow, deny, or ask per the user's rules.",
].join("\n")

export async function registerBrowserTool(ctx: Plugin.Context, state: PluginState): Promise<() => Promise<void>> {
  const registration = await ctx.tool.transform((editor) => {
    editor.add({
      name: "browser",
      description: DESCRIPTION,
      options: { permission: "browser" },
      input: BrowserInput,
      execute: async (input) => {
        switch (input.operation) {
          case "status":
            return statusResult(state)
          case "pair":
            return pairResult(state)
          case "tabs":
            return tabsResult(state)
          case "open":
            return openResult(state, input.url)
          case "group":
            return groupResult(state, input.tabId)
          case "snapshot":
            return snapshotResult(state, input.tabId)
          case "pointer":
            return pointerResult(state, {
              tabId: input.tabId,
              ref: input.ref,
              selector: input.selector,
              x: input.x,
              y: input.y,
              click: input.click,
              text: input.text,
            })
          case "text":
            return textResult(state, input.tabId)
          case "navigate":
            return navigateResult(state, input.tabId, input.url)
        }
      },
    })
  })
  return () => registration.dispose()
}
