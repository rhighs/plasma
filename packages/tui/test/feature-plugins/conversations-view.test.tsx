/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import type { ChannelPost, ChannelSummary, MailboxInfo } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { resolveThemeDocument } from "@supercode/theme/tui"
import { ConversationsPage } from "../../src/feature-plugins/orchestration/conversations"
import { builtinTheme } from "../../src/theme"

const theme = resolveThemeDocument(builtinTheme("darkened"), "dark")

const summary = (id: string, name: string, unread: number, mentions: number, topic?: string): ChannelSummary => ({
  channel: {
    id,
    rootID: "ses_root",
    name,
    rule: "tree",
    createdBy: "user",
    seq: 3,
    time: { created: 0 },
    ...(topic ? { topic } : {}),
  },
  member: true,
  notify: "all",
  unread,
  mentions,
})

const post = (seq: number, from: string, text: string, replyTo?: string): ChannelPost => ({
  id: `chp_${seq}`,
  channelID: "chn_tree",
  seq,
  from,
  text,
  mentions: [],
  ...(replyTo ? { replyTo } : {}),
  time: { created: seq * 60_000 },
})

const message = (
  id: string,
  from: string,
  to: string,
  text: string,
  kind: MailboxInfo["kind"] = "message",
): MailboxInfo => ({
  id,
  from,
  to,
  kind,
  text,
  time: { created: 100_000 },
})

function setup() {
  const posts: ChannelPost[] = [
    post(1, "ses_alice", "migrated the schema"),
    post(2, "ses_bob", "@alice did you run the backfill?"),
    post(3, "ses_alice", "yes, all rows", "chp_2"),
  ]
  const mail: MailboxInfo[] = [
    message("mbx_1", "ses_root", "ses_alice", "take the migration", "request"),
    message("mbx_2", "ses_alice", "ses_root", "done", "result"),
  ]
  const names = { ses_root: "lead", ses_alice: "alice", ses_bob: "bob" }
  const handlers = new Map<string, () => void>()
  const layers: (() => Layer)[] = []
  const sent: string[] = []
  const ctx = {
    theme,
    data: {
      on: (type: string, fn: () => void) => {
        handlers.set(type, fn)
        return () => {}
      },
    },
    ui: { toast: { show: () => {} } },
    keymap: { layer: (fn: () => Layer) => layers.push(fn) },
    client: {
      channel: {
        list: async () => [
          summary("chn_tree", "tree", 2, 1, "move auth tables to v2"),
          summary("chn_plan", "plan", 0, 0),
        ],
        read: async (input: { channelID: string; last?: number }) =>
          input.channelID === "chn_tree" && input.last ? posts : [],
        members: async () => [],
        delete: async () => {},
        post: async (input: { text: string }) => {
          sent.push(input.text)
          posts.push(post(posts.length + 1, "user", input.text))
          return { post: posts.at(-1), pushed: 0 }
        },
      },
      mailbox: { tree: async () => ({ data: mail, names }) },
    },
  } as unknown as Context
  const press = (key: string) => {
    for (const fn of layers.toReversed()) {
      const layer = fn()
      if (layer.enabled && !layer.enabled()) continue
      const cmd = layer.commands?.find((c) => c.bind?.split(",").includes(key) && enabled(c.enabled))
      if (cmd) return void cmd.run()
    }
  }
  return { ctx, posts, mail, handlers, sent, press }
}

type Layer = {
  enabled?: () => boolean
  commands?: { bind?: string; enabled?: boolean | (() => boolean); run: () => unknown }[]
}

const enabled = (value: boolean | (() => boolean) | undefined) =>
  typeof value === "function" ? value() : value !== false

const settle = () => new Promise((resolve) => setTimeout(resolve, 150))

test("lists channels and direct pairs and shows a threaded channel transcript", async () => {
  const { ctx } = setup()
  const app = await testRender(
    () => <ConversationsPage context={ctx} sessionID="ses_root" channelID="chn_tree" onBack={() => {}} />,
    { width: 100, height: 20 },
  )
  try {
    await settle()
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toContain("Channels")
    expect(frame).toContain("#tree")
    expect(frame).toContain("2 @1")
    expect(frame).toContain("#plan")
    expect(frame).toContain("Direct")
    expect(frame).toContain("lead ↔ alice")
    expect(frame).toMatch(/00:0\d alice: migrated the schema/)
    expect(frame).toContain("bob: @alice did you run the backfill?")
    expect(frame).toMatch(/ {2}↳ .*alice: yes, all rows/)
  } finally {
    app.renderer.destroy()
  }
})

test("a direct conversation shows kind tags, is read only, and live events add lines", async () => {
  const { ctx, mail, handlers, press } = setup()
  const app = await testRender(() => <ConversationsPage context={ctx} sessionID="ses_root" onBack={() => {}} />, {
    width: 100,
    height: 20,
  })
  try {
    await settle()
    await app.renderOnce()
    press("down")
    press("down")
    await settle()
    await app.renderOnce()
    let frame = app.captureCharFrame()
    expect(frame).toContain("lead ↔ alice")
    expect(frame).toContain("read only")
    expect(frame).toContain("lead [request]: take the migration")
    expect(frame).toContain("alice [result]: done")

    press("return")
    await settle()
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("you ›")

    mail.push(message("mbx_3", "ses_root", "ses_alice", "thanks, next: docs"))
    handlers.get("mailbox.sent")?.()
    await settle()
    await app.renderOnce()
    frame = app.captureCharFrame()
    expect(frame).toContain("lead: thanks, next: docs")
  } finally {
    app.renderer.destroy()
  }
})

test("a reply to an older post stays in time order and quotes its parent", async () => {
  const { ctx, posts } = setup()
  posts.push(post(4, "ses_bob", "unrelated chatter"), post(5, "ses_bob", "late follow-up on the schema", "chp_1"))
  const app = await testRender(
    () => <ConversationsPage context={ctx} sessionID="ses_root" channelID="chn_tree" onBack={() => {}} />,
    { width: 100, height: 24 },
  )
  try {
    await settle()
    await app.renderOnce()
    const frame = app.captureCharFrame()
    const rows = frame.split("\n")
    const quote = rows.findIndex((row) => row.includes("┆ alice: migrated the schema"))
    expect(quote).toBeGreaterThan(rows.findIndex((row) => row.includes("unrelated chatter")))
    expect(rows[quote + 1]).toMatch(/↳ .*bob: late follow-up on the schema/)
    expect(frame).not.toContain("┆ bob: @alice did you run the backfill?")
  } finally {
    app.renderer.destroy()
  }
})

test("new posts while scrolled up keep the position and show a jump hint", async () => {
  const { ctx, posts, handlers, press } = setup()
  posts.push(...Array.from({ length: 30 }, (_, idx) => post(idx + 4, "ses_bob", `progress ${idx + 1}`)))
  const app = await testRender(
    () => <ConversationsPage context={ctx} sessionID="ses_root" channelID="chn_tree" onBack={() => {}} />,
    { width: 100, height: 20 },
  )
  try {
    await settle()
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("progress 30")
    press("tab")
    press("pageup")
    press("pageup")
    await app.renderOnce()
    const before = app.captureCharFrame()
    expect(before).not.toContain("progress 30")

    posts.push(post(34, "ses_alice", "fresh news"))
    handlers.get("channel.posted")?.()
    await settle()
    await app.renderOnce()
    const after = app.captureCharFrame()
    expect(after).not.toContain("fresh news")
    expect(after).toContain("1 new below")

    press("end")
    await app.renderOnce()
    const latest = app.captureCharFrame()
    expect(latest).toContain("fresh news")
    expect(latest).not.toContain("new below")
  } finally {
    app.renderer.destroy()
  }
})

test("j and k move through the list like the arrow keys", async () => {
  const { ctx, press } = setup()
  const app = await testRender(
    () => <ConversationsPage context={ctx} sessionID="ses_root" channelID="chn_tree" onBack={() => {}} />,
    { width: 100, height: 20 },
  )
  try {
    await settle()
    await app.renderOnce()
    press("j")
    await settle()
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("› #plan")
    press("k")
    await settle()
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("› #tree")
  } finally {
    app.renderer.destroy()
  }
})

test("enter on a channel opens the input and posts as the user", async () => {
  const { ctx, sent, press } = setup()
  const app = await testRender(
    () => <ConversationsPage context={ctx} sessionID="ses_root" channelID="chn_tree" onBack={() => {}} />,
    { width: 100, height: 20 },
  )
  try {
    await settle()
    await app.renderOnce()
    press("return")
    await settle()
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("you ›")
    await app.mockInput.typeText("@bob please review")
    app.mockInput.pressEnter()
    await settle()
    await app.renderOnce()
    expect(sent).toEqual(["@bob please review"])
    expect(app.captureCharFrame()).toContain("you: @bob please review")
  } finally {
    app.renderer.destroy()
  }
})

test("the header keeps the channel name and its topic on separate lines", async () => {
  const { ctx } = setup()
  const app = await testRender(
    () => <ConversationsPage context={ctx} sessionID="ses_root" channelID="chn_tree" onBack={() => {}} />,
    { width: 120, height: 20 },
  )
  try {
    await settle()
    await app.renderOnce()
    const rows = app.captureCharFrame().split("\n")
    const name = rows.findIndex((row) => row.includes("#tree") && !row.includes("›"))
    const topic = rows.findIndex((row) => row.includes("move auth tables to v2"))
    expect(name).toBeGreaterThanOrEqual(0)
    expect(topic).toBe(name + 1)
  } finally {
    app.renderer.destroy()
  }
})
