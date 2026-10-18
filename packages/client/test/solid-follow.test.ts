import { expect, test } from "bun:test"
import { createRoot } from "solid-js"
import { createData, type CreateDataInput } from "../src/solid"
import { Supercode, type SupercodeEvent } from "../src/promise"

test("events for a session this client does not follow leave no transcript", () => {
  const setup = fixture()
  try {
    setup.stream("ses_foreign")
    expect(setup.data.session.message.list("ses_foreign")).toEqual([])
    expect(setup.data.session.message.get("ses_foreign", "msg_step")).toBeUndefined()
    // Status and the small inbox list stay live for tab and session-list indicators.
    expect(setup.data.session.status("ses_foreign")).toBe("running")
    expect(setup.data.session.pending.list("ses_foreign").map((item) => item.id)).toEqual(["msg_queued"])
  } finally {
    setup.dispose()
  }
})

test("a followed session and the children created under it project live events", async () => {
  const setup = fixture()
  try {
    await setup.data.session.message.sync("ses_main")
    setup.emit({
      id: "evt_child",
      created: 1,
      type: "session.created",
      durable: { aggregateID: "ses_child", seq: 1, version: 1 },
      data: { sessionID: "ses_child", parentID: "ses_main", projectID: "project", location, slug: "child" },
    })
    setup.emit({
      id: "evt_other",
      created: 1,
      type: "session.created",
      durable: { aggregateID: "ses_other", seq: 1, version: 1 },
      data: { sessionID: "ses_other", parentID: "ses_foreign", projectID: "project", location, slug: "other" },
    })
    for (const sessionID of ["ses_main", "ses_child", "ses_other"]) setup.stream(sessionID)
    for (const sessionID of ["ses_main", "ses_child"]) {
      expect(setup.data.session.message.list(sessionID).map((item) => item.id)).toEqual(["msg_queued", "msg_step"])
      expect(setup.data.session.pending.list(sessionID).map((item) => item.id)).toEqual(["msg_queued"])
    }
    expect(setup.data.session.message.list("ses_other")).toEqual([])
  } finally {
    setup.dispose()
  }
})

const location = { directory: "/project" }

function fixture() {
  const listeners = new Set<Parameters<CreateDataInput["event"]["listen"]>[0]>()
  const api = Supercode.make({
    baseUrl: "http://supercode.local",
    fetch: async () => Response.json({ data: [], cursor: {} }),
  })
  const root = createRoot((dispose) => ({
    dispose,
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
    }),
  }))
  const emit = (details: SupercodeEvent) => listeners.forEach((listener) => listener({ name: details.type, details }))
  return {
    ...root,
    emit,
    stream(sessionID: string) {
      const durable = { aggregateID: sessionID, seq: 2, version: 1 as const }
      emit({ id: "evt_run", created: 2, type: "session.execution.started", durable, data: { sessionID } })
      emit({
        id: "evt_queued",
        created: 2,
        type: "session.inbox.enqueued",
        durable,
        data: {
          sessionID,
          inboxID: "msg_queued",
          item: { type: "user", delivery: "queue", payload: { text: "next" } },
        },
      })
      emit({
        id: "evt_step",
        created: 2,
        type: "session.step.started",
        durable,
        data: {
          sessionID,
          assistantMessageID: "msg_step",
          agent: "build",
          model: { providerID: "fixture", id: "fixture" },
          started: 2,
        },
      })
      emit({
        id: "evt_text",
        created: 2,
        type: "session.text.started",
        durable,
        data: { sessionID, assistantMessageID: "msg_step", ordinal: 0 },
      })
      emit({
        id: "evt_delta",
        created: 2,
        type: "session.text.delta",
        data: { sessionID, assistantMessageID: "msg_step", ordinal: 0, delta: "streamed" },
      })
    },
  }
}
