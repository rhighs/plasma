import { expect, test } from "bun:test"
import { createRoot } from "solid-js"
import { createData, type CreateDataInput } from "../src/solid"
import { Supercode, type SessionInfo, type SupercodeEvent, type TeamInfo } from "../src/promise"

type Listener = Parameters<CreateDataInput["event"]["listen"]>[0]

const info = (id: string): SessionInfo => ({
  id,
  projectID: "project",
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  outcome: "succeeded",
  time: { created: 0, updated: 0 },
  location: { directory: "/project" },
})

const team: TeamInfo = {
  id: "team_1",
  name: "crew",
  leadSessionID: "ses_lead",
  members: [
    { name: "alice", sessionID: "ses_a", agent: "build" },
    { name: "bob", sessionID: "ses_b", agent: "build" },
  ],
  time: { created: 1, updated: 1 },
}

const setup = (handle: (url: URL) => Response) => {
  const listeners = new Set<Listener>()
  const urls: string[] = []
  const api = Supercode.make({
    baseUrl: "http://supercode.local",
    fetch: async (input, init) => {
      const url = new URL((input instanceof Request ? input : new Request(input, init)).url)
      urls.push(url.pathname + url.search)
      return handle(url)
    },
  })
  return createRoot((dispose) => ({
    data: createData({
      api: () => api,
      directory: "/project",
      event: {
        on: () => () => {},
        listen(handler) {
          listeners.add(handler)
          return () => listeners.delete(handler)
        },
      },
      connection: { status: () => "connected" },
    }),
    urls,
    emit: (details: SupercodeEvent) => listeners.forEach((fn) => fn({ name: details.type, details })),
    dispose,
  }))
}

test("inserts activated skill messages live", async () => {
  const ctx = setup(() => Response.json({ data: [], cursor: {} }))
  try {
    await ctx.data.session.message.sync("ses_live")
    ctx.emit({
      id: "evt_skill",
      created: 5,
      type: "session.skill.activated",
      durable: { aggregateID: "ses_live", seq: 1, version: 1 },
      data: { sessionID: "ses_live", id: "skill_x", name: "review", text: "Skill body" },
    })
    expect(ctx.data.session.message.list("ses_live")).toEqual([
      {
        id: "msg_skill",
        type: "skill",
        skill: "skill_x",
        name: "review",
        text: "Skill body",
        metadata: undefined,
        time: { created: 5 },
      },
    ])
  } finally {
    ctx.dispose()
  }
})

test("syncs a forked session", async () => {
  const ctx = setup((url) => {
    if (url.pathname === "/api/session/ses_fork") return Response.json({ data: info("ses_fork") })
    throw new Error(`Unexpected request: ${url.pathname}`)
  })
  try {
    ctx.emit({
      id: "evt_fork",
      created: 5,
      type: "session.forked",
      durable: { aggregateID: "ses_fork", seq: 1, version: 2 },
      data: { sessionID: "ses_fork", parentID: "ses_parent", boundary: { type: "through", messageID: "msg_1" } },
    })
    await wait(() => ctx.data.session.get("ses_fork") !== undefined)
    expect(ctx.data.session.get("ses_fork")?.id).toBe("ses_fork")
  } finally {
    ctx.dispose()
  }
})

test("tracks team roster and unread mailbox counts", async () => {
  const ctx = setup((url) => {
    if (url.pathname === "/api/session/ses_lead/team") return Response.json({ data: null })
    if (url.pathname === "/api/session/ses_a/mailbox")
      return Response.json({
        data: [
          {
            id: "mbx_old",
            from: "user",
            to: "ses_a",
            kind: "message",
            text: "hi",
            payload: null,
            time: { created: 1 },
          },
        ],
      })
    throw new Error(`Unexpected request: ${url.pathname}`)
  })
  try {
    await ctx.data.team.sync("ses_lead")
    expect(ctx.data.team.get("ses_lead")).toBeUndefined()
    ctx.emit({ id: "evt_team", created: 2, type: "team.updated", data: { team } })
    expect(ctx.data.team.get("ses_lead")?.members.map((m) => m.name)).toEqual(["alice", "bob"])
    expect(ctx.data.team.get("ses_b")?.id).toBe("team_1")

    await ctx.data.team.unread.sync("ses_a")
    expect(ctx.data.team.unread.count("ses_a")).toBe(1)
    const sent = (id: string, to: string): SupercodeEvent => ({
      id: `evt_${id}`,
      created: 3,
      type: "mailbox.sent",
      data: { message: { id, from: "ses_lead", to, kind: "message", text: "go", payload: null, time: { created: 3 } } },
    })
    ctx.emit(sent("mbx_1", "ses_a"))
    ctx.emit(sent("mbx_1", "ses_a"))
    ctx.emit(sent("mbx_2", "ses_b"))
    expect(ctx.data.team.unread.count("ses_a")).toBe(2)
    expect(ctx.data.team.unread.count("ses_b")).toBe(1)
    ctx.emit({ id: "evt_read", created: 4, type: "mailbox.read", data: { id: "mbx_1", to: "ses_a", read: 4 } })
    expect(ctx.data.team.unread.count("ses_a")).toBe(1)
    expect(ctx.urls).toEqual(["/api/session/ses_lead/team", "/api/session/ses_a/mailbox?unread=true"])
  } finally {
    ctx.dispose()
  }
})

async function wait(check: () => boolean) {
  const started = Date.now()
  while (!check()) {
    if (Date.now() - started > 2_000) throw new Error("Timed out waiting for condition")
    await Bun.sleep(10)
  }
}
