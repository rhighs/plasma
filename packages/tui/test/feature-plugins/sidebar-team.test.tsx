/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { RGBA } from "@opentui/core"
import { testRender } from "@opentui/solid"
import type { TeamInfo } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { createSignal } from "solid-js"
import { SidebarTeam } from "../../src/feature-plugins/team"

const team: TeamInfo = {
  id: "team_1",
  name: "crew",
  leadSessionID: "ses_lead",
  members: [
    { name: "alice", sessionID: "ses_a", agent: "build" },
    { name: "bob", sessionID: "ses_b", agent: "review" },
  ],
  time: { created: 1, updated: 1 },
}

function context() {
  const color = RGBA.fromInts(200, 200, 200)
  const [info, setInfo] = createSignal<TeamInfo | undefined>()
  const [unread, setUnread] = createSignal<Record<string, number>>({})
  const synced: string[] = []
  const ctx = {
    theme: {
      text: { base: color, muted: color, feedback: { success: { base: color }, info: { base: color } } },
    },
    data: {
      session: { status: (id: string) => (id === "ses_a" ? "running" : "idle") },
      team: {
        get: () => info(),
        sync: async (id: string) => void synced.push(`team:${id}`),
        unread: {
          count: (id: string) => unread()[id] ?? 0,
          sync: async (id: string) => void synced.push(`unread:${id}`),
        },
      },
    },
  } as unknown as Context
  return { ctx, setInfo, setUnread, synced }
}

test("team section stays hidden without a team", async () => {
  const { ctx, synced } = context()
  const app = await testRender(() => <SidebarTeam context={ctx} sessionID="ses_lead" />, { width: 42, height: 8 })
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("Team")
    expect(synced).toEqual(["team:ses_lead"])
  } finally {
    app.renderer.destroy()
  }
})

test("team section lists members with activity glyphs and unread counts", async () => {
  const { ctx, setInfo, setUnread, synced } = context()
  const app = await testRender(() => <SidebarTeam context={ctx} sessionID="ses_lead" />, { width: 42, height: 8 })
  try {
    setInfo(team)
    setUnread({ ses_b: 2 })
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toContain("Team crew")
    expect(frame).toContain("2 unread")
    expect(frame).toMatch(/◆ alice\s+build/)
    expect(frame).toMatch(/○ bob\s+review\s+2✉/)
    expect(synced).toEqual(["team:ses_lead", "unread:ses_lead", "unread:ses_a", "unread:ses_b"])
  } finally {
    app.renderer.destroy()
  }
})
