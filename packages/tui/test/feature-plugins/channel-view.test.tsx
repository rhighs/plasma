/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import type { ChannelSummary } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { resolveThemeDocument } from "@supercode/theme/tui"
import { ChannelList } from "../../src/feature-plugins/orchestration/channel"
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

function context() {
  const summaries: ChannelSummary[] = [
    { channel: info("chn_tree", "tree"), member: true, notify: "mentions", unread: 3, mentions: 1 },
    { channel: info("chn_plan", "plan"), member: true, notify: "mentions", unread: 0, mentions: 0 },
  ]
  const ctx = {
    theme,
    data: { on: () => () => {} },
    client: { channel: { list: async () => summaries } },
  } as unknown as Context
  return { ctx }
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
