import { expect, test } from "bun:test"
import { createRoot } from "solid-js"
import { createData, type CreateDataInput } from "../src/solid"
import { Supercode, type SupercodeEvent, type SessionInboxItem } from "../src/promise"

const sessionID = "ses_revert"

// A prompt queued before its turn keeps its admission ID but lands later in the transcript.
const messages = [
  { id: "msg_0001", type: "user", text: "First", time: { created: 1 } },
  { id: "msg_0004", type: "user", text: "Steered", time: { created: 4 } },
  { id: "msg_0002", type: "user", text: "Queued", time: { created: 2 } },
]

// Admitted before the boundary was delivered, so the committed revert keeps it pending.
const queued: SessionInboxItem = {
  id: "msg_0003",
  sessionID,
  type: "user",
  delivery: "queue",
  time: { created: 3 },
  payload: { text: "Still queued" },
}

test("cuts committed revert messages by transcript position and reconciles pending input", async () => {
  const listeners = new Set<Parameters<CreateDataInput["event"]["listen"]>[0]>()
  const api = Supercode.make({
    baseUrl: "http://supercode.local",
    fetch: async (input, init) => {
      const path = new URL((input instanceof Request ? input : new Request(input, init)).url).pathname
      if (path === `/api/session/${sessionID}/message`)
        return Response.json({ data: messages.toReversed(), cursor: {} })
      if (path === `/api/session/${sessionID}/inbox`) return Response.json({ data: [queued] })
      return Response.json({})
    },
  })
  const setup = createRoot((dispose) => ({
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
    dispose,
  }))
  try {
    await setup.data.session.message.sync(sessionID)
    await setup.data.session.pending.sync(sessionID)
    // Pending input is listed after the transcript until it is delivered.
    expect(setup.data.session.message.list(sessionID).map((message) => message.id)).toEqual([
      "msg_0001",
      "msg_0004",
      "msg_0002",
      "msg_0003",
    ])

    const committed: SupercodeEvent = {
      id: "evt_committed",
      created: 5,
      type: "session.revert.committed",
      durable: { aggregateID: sessionID, seq: 5, version: 1 },
      data: { sessionID, to: "msg_0002" },
    }
    listeners.forEach((listener) => listener({ name: committed.type, details: committed }))

    expect(setup.data.session.message.list(sessionID).map((message) => message.id)).toEqual(["msg_0001", "msg_0004"])
    await wait(() => setup.data.session.pending.list(sessionID).some((item) => item.id === queued.id))
    expect(setup.data.session.message.list(sessionID).map((message) => message.id)).toEqual([
      "msg_0001",
      "msg_0004",
      "msg_0003",
    ])
  } finally {
    setup.dispose()
  }
})

async function wait(check: () => boolean) {
  const started = Date.now()
  while (!check()) {
    if (Date.now() - started > 2_000) throw new Error("Timed out waiting for condition")
    await Bun.sleep(10)
  }
}
