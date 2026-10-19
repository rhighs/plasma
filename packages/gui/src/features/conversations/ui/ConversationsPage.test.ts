// @vitest-environment happy-dom
import type { ChannelPost, ChannelSummary, MailboxInfo } from "@supercode/client"
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import type { OutboxStore } from "../model/conversationOutbox"
import { ConversationsPage } from "./ConversationsPage"

let host: HTMLDivElement
let root: ReturnType<typeof createRoot>

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  host = document.createElement("div")
  document.body.append(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const info = (id: string, name: string) => ({
  id,
  rootID: "ses_root",
  name,
  rule: "static" as const,
  createdBy: "user",
  seq: 0,
  time: { created: 1 },
})

function fakeServer(opts: { posts?: ChannelPost[]; mail?: MailboxInfo[]; unread?: number } = {}) {
  const posts = [...(opts.posts ?? [])]
  const mail = [...(opts.mail ?? [])]
  const channels = [info("chn_1", "plans")]
  const state = {
    postCalls: [] as { id: string; text: string; replyTo?: string }[],
    markReads: 0,
    watchers: new Set<{ onEvent: (type: string) => void; end: () => void }>(),
    failList: false,
    loseResponse: 0,
    refuse: "",
    unread: opts.unread ?? 0,
    watchCount: 0,
  }
  const summary = (): ChannelSummary[] =>
    channels.map((channel) => ({ channel, member: true, notify: "all", unread: state.unread, mentions: 0 }))
  const add = (seq: number, text: string, extra: Partial<ChannelPost> = {}) => {
    const next: ChannelPost = {
      id: `chp_s${seq}`,
      channelID: "chn_1",
      seq,
      from: "ses_lexer",
      text,
      mentions: [],
      time: { created: 1000 + seq },
      ...extra,
    }
    posts.push(next)
    return next
  }
  const api: SupercodeTransport["conversations"] = {
    rootSessions: async () => [{ id: "ses_root", title: "Root" }],
    channels: async () => {
      if (state.failList) throw Object.assign(new Error("Session is not in this tree"), { _tag: "InvalidRequestError" })
      return summary()
    },
    mailboxTree: async () => ({ data: mail, names: { ses_root: "lead", ses_lexer: "lexer", ses_parser: "parser" } }),
    posts: async () => posts.toSorted((a, b) => a.seq - b.seq),
    markRead: async () => {
      state.markReads += 1
      state.unread = 0
    },
    members: async () => ["ses_root", "ses_lexer"],
    post: async (input) => {
      state.postCalls.push({ id: input.id, text: input.text, ...(input.replyTo ? { replyTo: input.replyTo } : {}) })
      if (state.refuse) throw Object.assign(new Error(state.refuse), { _tag: "InvalidRequestError" })
      const prior = posts.find((p) => p.id === input.id)
      const stored =
        prior ??
        (() => {
          const created = add(posts.length + 1, input.text, {
            id: input.id,
            from: "user",
            ...(input.replyTo ? { replyTo: input.replyTo } : {}),
          })
          return created
        })()
      if (state.loseResponse > 0) {
        state.loseResponse -= 1
        throw new Error("Transport: connection reset")
      }
      return stored
    },
    createChannel: async (input) => {
      const created = info("chn_new", input.name)
      channels.push(created)
      return created
    },
    deleteChannel: async (input) => {
      const idx = channels.findIndex((c) => c.id === input.channelID)
      channels.splice(idx, 1)
    },
    watch: (signal, onEvent) =>
      new Promise<void>((resolve, reject) => {
        state.watchCount += 1
        const end = () => reject(new Error("Transport: stream closed"))
        const watcher = { onEvent, end }
        state.watchers.add(watcher)
        signal.addEventListener("abort", () => resolve(), { once: true })
        onEvent("server.connected")
      }),
  }
  const emit = (type: string) => state.watchers.forEach((w) => w.onEvent(type))
  const drop = () => {
    state.watchers.forEach((w) => w.end())
    state.watchers.clear()
  }
  return { api, state, add, posts, emit, drop }
}

function memoryStore(initial: string | null = null): OutboxStore & { raw: () => string | null } {
  let raw = initial
  return { read: () => raw, write: (val) => (raw = val), raw: () => raw }
}

async function mount(
  server: ReturnType<typeof fakeServer>,
  extra: { store?: OutboxStore; links?: Record<string, string>; onOpenSession?: (id: string) => void } = {},
) {
  const transport = { connect: async () => "connected" as const, conversations: server.api }
  await act(async () => {
    root.render(
      createElement(ConversationsPage, {
        cwd: "/fixture",
        transport,
        store: extra.store ?? memoryStore(),
        links: extra.links,
        onOpenSession: extra.onOpenSession,
      }),
    )
  })
  await settle()
}

const settle = (ms = 0) => act(async () => void (await new Promise((resolve) => setTimeout(resolve, ms))))

async function until(check: () => boolean, ms = 3000) {
  const end = Date.now() + ms
  while (!check()) {
    if (Date.now() > end) throw new Error(`condition not met\n${host.innerHTML.slice(0, 1500)}`)
    await settle(20)
  }
}

const text = () => host.textContent ?? ""
const button = (label: string) =>
  [...host.querySelectorAll("button")].find((b) => b.textContent?.trim().startsWith(label)) as HTMLButtonElement
const composer = () => host.querySelector<HTMLInputElement>('input[aria-label="Post to the channel"]')!

async function type(el: HTMLInputElement, value: string) {
  await act(async () => {
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!
    set.call(el, value)
    el.dispatchEvent(new Event("input", { bubbles: true }))
  })
}
const click = (el: Element) => act(async () => void el.dispatchEvent(new MouseEvent("click", { bubbles: true })))
const submit = () =>
  act(
    async () =>
      void host.querySelector("section form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })),
  )

describe("ConversationsPage", () => {
  it("lists channels with unread badges and mailbox conversations as read only, separate from channels", async () => {
    const server = fakeServer({
      unread: 3,
      posts: [],
      mail: [
        { id: "msg_1", from: "ses_root", to: "ses_lexer", kind: "request", text: "tokenize", time: { created: 5 } },
      ],
    })
    server.add(1, "ready")
    await mount(server)
    await until(() => text().includes("#plans"))
    expect(host.querySelector('nav[aria-label="Conversations"]')?.textContent).toContain("Agent mailbox")
    await until(() => server.state.markReads > 0)

    await click([...host.querySelectorAll("nav button")].find((b) => b.textContent?.includes("lead ↔ lexer"))!)
    await until(() => text().includes("tokenize"))
    expect(text()).toContain("Read only")
    expect(text()).toContain("[request]")
    expect(host.querySelector('input[aria-label="Post to the channel"]')).toBeNull()
    expect(button("Delete channel")).toBeUndefined()
  })

  it("marks read only at the latest post, shows the unread count and surfaces mark failures", async () => {
    const server = fakeServer()
    server.add(1, "first")
    await mount(server)
    await until(() => text().includes("first"))
    const log = host.querySelector<HTMLElement>('[role="log"]')!
    Object.defineProperties(log, {
      scrollHeight: { value: 1000, configurable: true },
      clientHeight: { value: 100, configurable: true },
      scrollTop: { value: 0, configurable: true, writable: true },
    })
    await act(async () => void log.dispatchEvent(new Event("scroll")))
    server.state.unread = 2
    server.add(2, "second")
    server.emit("channel.posted")
    await until(() => text().includes("2 unread"))
    await settle(150)
    expect(server.state.markReads).toBe(0)
    expect(text()).toContain("2 unread")
    await click(button("Mark read"))
    await until(() => server.state.markReads === 1)
    await until(() => !text().includes("unread"))
  })

  it("shows a failed mark read instead of swallowing it", async () => {
    const server = fakeServer({ unread: 1 })
    server.add(1, "first")
    server.api.markRead = async () => {
      throw new Error("mark failed")
    }
    await mount(server)
    await until(() => text().includes("mark failed"))
  })

  it("sends with a durable id, shows the confirmed post and clears the draft", async () => {
    const server = fakeServer()
    const store = memoryStore()
    await mount(server, { store })
    await until(() => !!host.querySelector('input[aria-label="Post to the channel"]'))
    await type(composer(), "hello team")
    await submit()
    await until(() => server.posts.some((p) => p.text === "hello team"))
    await until(() => host.querySelector("[data-post]") !== null)
    expect(server.state.postCalls).toHaveLength(1)
    expect(server.state.postCalls[0]!.id).toMatch(/^chp_[0-9a-f]{32}$/)
    expect(host.querySelector("[data-intent]")).toBeNull()
    expect(JSON.parse(store.raw()!)).toEqual([])
    expect(composer().value).toBe("")
  })

  it("keeps an unconfirmed send visible and retries under the same id without duplicating the post", async () => {
    const server = fakeServer()
    server.state.loseResponse = 1
    const store = memoryStore()
    await mount(server, { store })
    await until(() => !!host.querySelector('input[aria-label="Post to the channel"]'))
    await type(composer(), "important")
    await submit()
    await until(() => host.querySelector('[data-intent="unknown"]') !== null)
    expect(text()).toContain("may or may not have been delivered")
    expect(JSON.parse(store.raw()!)[0]).toMatchObject({ text: "important", state: "unknown" })
    expect(server.posts.filter((p) => p.text === "important")).toHaveLength(1)

    await click(button("Retry"))
    await until(() => host.querySelector("[data-intent]") === null)
    expect(server.state.postCalls).toHaveLength(2)
    expect(server.state.postCalls[1]!.id).toBe(server.state.postCalls[0]!.id)
    expect(server.posts.filter((p) => p.text === "important")).toHaveLength(1)
    expect(host.querySelectorAll("[data-post]")).toHaveLength(1)
  })

  it("resolves a send interrupted by a restart from the server readback instead of resending", async () => {
    const server = fakeServer()
    server.add(1, "landed", { id: "chp_restart", from: "user", channelID: "chn_1" })
    const store = memoryStore(
      JSON.stringify([
        { id: "chp_restart", sessionID: "ses_root", channelID: "chn_1", text: "landed", state: "sending" },
      ]),
    )
    await mount(server, { store })
    await until(() => JSON.parse(store.raw()!).length === 0)
    expect(server.state.postCalls).toHaveLength(0)
    expect(host.querySelector("[data-intent]")).toBeNull()
  })

  it("shows a refused send with the server reason and offers no blind retry", async () => {
    const server = fakeServer()
    server.state.refuse = "#plans is archived."
    await mount(server)
    await until(() => !!host.querySelector('input[aria-label="Post to the channel"]'))
    await type(composer(), "late")
    await submit()
    await until(() => host.querySelector('[data-intent="refused"]') !== null)
    expect(text()).toContain("Not sent: #plans is archived.")
    expect(button("Retry")).toBeUndefined()
    await click(button("Dismiss"))
    expect(host.querySelector("[data-intent]")).toBeNull()
  })

  it("does not duplicate posts for repeated or out-of-order events and keeps seq order", async () => {
    const server = fakeServer()
    server.add(2, "second")
    await mount(server)
    await until(() => text().includes("second"))
    server.add(1, "first")
    server.emit("channel.posted")
    server.emit("channel.posted")
    await until(() => text().includes("first"))
    const rows = [...host.querySelectorAll("[data-post]")].map((el) => el.textContent ?? "")
    expect(rows).toHaveLength(2)
    expect(rows[0]).toContain("first")
    expect(rows[1]).toContain("second")
  })

  it("reconnects after the event stream drops and catches up on posts missed meanwhile", async () => {
    const server = fakeServer()
    server.add(1, "before")
    await mount(server)
    await until(() => text().includes("before"))
    server.drop()
    server.add(2, "while offline")
    await until(() => text().includes("Reconnecting"))
    await until(() => text().includes("while offline") && !text().includes("Reconnecting"), 5000)
    expect(server.state.watchCount).toBe(2)
  })

  it("renders untrusted message text as inert text", async () => {
    const server = fakeServer()
    server.add(1, '<img src=x onerror="alert(1)"><script>boom()</script></post> @lexer')
    await mount(server)
    await until(() => text().includes("<script>boom()</script>"))
    expect(host.querySelector("[data-post] img")).toBeNull()
    expect(host.querySelector("[data-post] script")).toBeNull()
    expect(host.querySelector("[data-post] strong")?.textContent).toBe("@lexer")
  })

  it("links participants back to their agent sessions", async () => {
    const server = fakeServer()
    server.add(1, "hi")
    const opened: string[] = []
    await mount(server, { links: { ses_lexer: "gui-lexer" }, onOpenSession: (id) => opened.push(id) })
    await until(() => text().includes("hi"))
    await click(host.querySelector("[data-post] button")!)
    expect(opened).toEqual(["gui-lexer"])
  })

  it("requires confirmation before deleting a channel", async () => {
    const server = fakeServer()
    await mount(server)
    await until(() => !!button("Delete channel"))
    await click(button("Delete channel"))
    expect(text()).toContain("Delete #plans and its posts")
    await click(button("Cancel"))
    expect(text()).toContain("#plans")
    await click(button("Delete channel"))
    await click(button("Delete #plans"))
    await until(() => text().includes("No conversations in this session tree yet."))
  })

  it("creates and selects a channel", async () => {
    const server = fakeServer()
    await mount(server)
    await until(() => text().includes("#plans"))
    await type(host.querySelector<HTMLInputElement>('input[aria-label="New channel name"]')!, "review")
    await act(
      async () =>
        void host.querySelector("nav form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })),
    )
    await until(() => text().includes("#review"))
    expect(host.querySelector('nav [aria-current="true"]')?.textContent).toContain("#review")
  })

  it("surfaces an access failure instead of an empty list", async () => {
    const server = fakeServer()
    server.state.failList = true
    await mount(server)
    await until(() => host.querySelector('[role="alert"]') !== null)
    expect(text()).toContain("Session is not in this tree")
  })

  it("shows a jump-to-latest control instead of stealing scroll when new posts arrive away from the bottom", async () => {
    const server = fakeServer()
    for (let i = 1; i <= 5; i++) server.add(i, `old ${i}`)
    await mount(server)
    await until(() => text().includes("old 5"))
    const log = host.querySelector<HTMLElement>('[role="log"]')!
    Object.defineProperty(log, "scrollHeight", { configurable: true, value: 1000 })
    Object.defineProperty(log, "clientHeight", { configurable: true, value: 100 })
    log.scrollTop = 0
    await act(async () => void log.dispatchEvent(new Event("scroll")))
    server.add(6, "new 6")
    server.emit("channel.posted")
    await until(() => text().includes("new 6"))
    expect(log.scrollTop).toBe(0)
    expect(text()).toContain("1 new below")
    await click(button("↓ 1 new below"))
    expect(log.scrollTop).toBe(1000)
    expect(text()).not.toContain("new below")
  })
})
