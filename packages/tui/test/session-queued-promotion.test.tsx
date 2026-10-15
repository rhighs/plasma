import { expect, test } from "bun:test"
import { createAppFixture } from "./fixture/app"
import { tmpdir } from "./fixture/fixture"
import { directory, json } from "./fixture/tui-client"

const session = {
  id: "ses_promotion",
  projectID: "proj_test",
  location: { directory },
  title: "Promotion fixture",
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 1, updated: 1 },
}

/** One queued prompt waiting in the session's inbox. */
const queuedPrompt = {
  id: "msg_queued_prompt",
  sessionID: session.id,
  time: { created: 2 },
  type: "user",
  payload: { text: "Queued follow-up" },
  delivery: "queue",
}

test("interrupting a run with a queued prompt asks to resume and the promotion becomes the turn", async () => {
  await using state = await tmpdir()
  const interrupts: { sessionID: string; resume: string | null }[] = []
  await using setup = await createAppFixture({
    width: 100,
    state: state.path,
    args: { sessionID: session.id },
    config: { animations: false, tabs: { mode: "off" } },
    fetch: (url, request) => {
      if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
      if (url.pathname === "/api/session/active") return json({ data: { [session.id]: { type: "running" } } })
      const id = url.pathname.match(/^\/api\/session\/([^/]+)(\/.*)?$/)
      if (!id || id[1] !== session.id) return undefined
      if (id[2] === undefined) return json({ data: session })
      if (id[2] === "/message") return json({ data: [], cursor: {} })
      if (id[2] === "/inbox") return json({ data: [queuedPrompt] })
      if (id[2] === "/form") return json({ data: [] })
      if (id[2] === "/permission") return json({ data: [] })
      if (id[2] === "/interrupt" && request.method === "POST") {
        interrupts.push({ sessionID: session.id, resume: url.searchParams.get("resume") })
        return json({ interrupted: true })
      }
      return undefined
    },
  })
  await setup.ready

  // The dock shows the parked queue before anything interrupts the run.
  await setup.waitForFrame((frame) => frame.includes("1 queued") && frame.includes("Queued follow-up"), {
    maxPasses: 100,
  })

  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitFor(() => interrupts.length === 1, { maxPasses: 100 })
  // Queued prompts survive the stop, so the interrupt requests continuation.
  expect(interrupts).toEqual([{ sessionID: session.id, resume: "true" }])

  // The server promotes the queued prompt: the dock shrinks and the prompt becomes the turn.
  setup.events.emit({
    id: "evt_delivered_queued",
    created: 3,
    type: "session.inbox.delivered",
    durable: { aggregateID: session.id, seq: 1, version: 1 },
    data: { sessionID: session.id, inboxID: queuedPrompt.id },
  })
  const frame = await setup.waitForFrame(
    (text) => !text.includes("1 queued") && /^(?:\s*│)?\s*› Queued follow-up/m.test(text),
    { maxPasses: 100 },
  )
  expect(frame).not.toContain("1 queued")
  if (process.env.SUPERCODE_AGENT_SCREENSHOTS) {
    await Bun.write(`${process.env.SUPERCODE_AGENT_SCREENSHOTS}/queued-prompt-promoted.txt`, frame)
  }
})
