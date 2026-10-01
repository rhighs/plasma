/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import type { ChannelPost, ChannelSummary, MailboxInfo } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { resolveThemeDocument } from "@supercode/theme/tui"
import { ConversationsPage } from "../../src/feature-plugins/orchestration/conversations"
import { builtinTheme } from "../../src/theme"

const theme = resolveThemeDocument(builtinTheme("darkened"), "dark")

const summary = (id: string, name: string, unread: number, mentions: number): ChannelSummary => ({
  channel: { id, rootID: "ses_root", name, rule: "tree", createdBy: "user", seq: 3, time: { created: 0 } },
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

const message = (id: string, from: string, to: string, text: string, kind: MailboxInfo["kind"] = "message"): MailboxInfo => ({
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
        list: async () => [summary("chn_tree", "tree", 2, 1), summary("chn_plan", "plan", 0, 0)],
        read: async (input: { channelID: string; last?: number }) =>
          input.channelID === "chn_tree" && input.last ? posts : [],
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
      const cmd = layer.commands?.find((c) => c.bind?.split(",").includes(key))
      if (cmd) return void cmd.run()
    }
  }
  return { ctx, posts, mail, handlers, sent, press }
}

type Layer = { enabled?: () => boolean; commands?: { bind?: string; run: () => unknown }[] }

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
    expect(frame).toMatch(/ {2}↳ \d\d:\d\d alice: yes, all rows/)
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
    expect(frame).toContain("lead ↔ alice · read only")
    expect(frame).toContain("lead [request]: take the migration")
    expect(frame).toContain("alice [result]: done")

    press("return")
    await settle()
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("Post as you")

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
    expect(app.captureCharFrame()).toContain("Post as you")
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
