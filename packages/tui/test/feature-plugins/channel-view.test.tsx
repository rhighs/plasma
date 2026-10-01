/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import type { ChannelPost, ChannelSummary } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { resolveThemeDocument } from "@supercode/theme/tui"
import { ChannelList, ChannelPage } from "../../src/feature-plugins/orchestration/channel"
import { builtinTheme } from "../../src/theme"

const theme = resolveThemeDocument(builtinTheme("darkened"), "dark")

const info = (id: string, name: string) => ({
  id,
  rootID: "ses_root",
  name,
  rule: "tree" as const,
  createdBy: "user",
  seq: 2,
  time: { created: 0 },
})

const post = (seq: number, from: string, text: string): ChannelPost => ({
  id: `chp_${seq}`,
  channelID: "chn_tree",
  seq,
  from,
  text,
  mentions: [],
  time: { created: seq },
})

function context() {
  const posts: ChannelPost[] = [post(1, "ses_alice", "migrated the schema"), post(2, "user", "great, ship it")]
  const summaries: ChannelSummary[] = [
    { channel: info("chn_tree", "tree"), member: true, notify: "mentions", unread: 3, mentions: 1 },
    { channel: info("chn_plan", "plan"), member: true, notify: "mentions", unread: 0, mentions: 0 },
  ]
  const sent: string[] = []
  const ctx = {
    theme,
    data: {
      on: () => () => {},
      session: { get: (id: string) => (id === "ses_alice" ? { id, title: "alice" } : undefined) },
    },
    ui: { toast: { show: () => {} } },
    keymap: { layer: () => {} },
    client: {
      channel: {
        list: async () => summaries,
        read: async () => posts,
        post: async (input: { text: string }) => {
          sent.push(input.text)
          posts.push(post(posts.length + 1, "user", input.text))
          return { post: posts.at(-1), pushed: 0 }
        },
      },
    },
  } as unknown as Context
  return { ctx, sent }
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 10))

test("channel list shows unread and mention counts", async () => {
  const { ctx } = context()
  const app = await testRender(() => <ChannelList context={ctx} sessionID="ses_root" onOpen={() => {}} />, {
    width: 40,
    height: 6,
  })
  try {
    await settle()
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toContain("Channels")
    expect(frame).toContain("#tree")
    expect(frame).toContain("3 @1")
    expect(frame).toContain("#plan")
  } finally {
    app.renderer.destroy()
  }
})

test("channel page shows posts and posts as the user", async () => {
  const { ctx, sent } = context()
  const app = await testRender(
    () => <ChannelPage context={ctx} sessionID="ses_root" channelID="chn_tree" onBack={() => {}} />,
    { width: 60, height: 12 },
  )
  try {
    await settle()
    await app.renderOnce()
    const before = app.captureCharFrame()
    expect(before).toContain("#tree")
    expect(before).toContain("alice: migrated the schema")
    expect(before).toContain("you: great, ship it")

    await app.mockInput.typeText("@alice rebase please")
    app.mockInput.pressEnter()
    await settle()
    await app.renderOnce()
    expect(sent).toEqual(["@alice rebase please"])
    expect(app.captureCharFrame()).toContain("you: @alice rebase please")
  } finally {
    app.renderer.destroy()
  }
})
