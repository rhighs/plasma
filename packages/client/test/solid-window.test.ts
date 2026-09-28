import { expect, test } from "bun:test"
import { createRoot } from "solid-js"
import { createData, type CreateDataInput } from "../src/solid"
import { Supercode, type SupercodeEvent, type SessionInfo, type SessionMessageInfo } from "../src/promise"

const model = { providerID: "fixture", id: "fixture" }
const tokens = { input: 10, output: 60, reasoning: 0, cache: { read: 0, write: 0 } }

// A long agent run: every step streams text and one tool call through the real store.
test("a long streamed session keeps a bounded transcript and heap", async () => {
  const setup = fixture()
  try {
    await setup.data.session.message.sync("ses_main")
    const heap = () => {
      Bun.gc(true)
      return process.memoryUsage().heapUsed
    }
    setup.run("ses_main", 0, 1_000)
    const warm = heap()
    // 5,000 steps: 10,000 parts, ~350k tokens of streamed text and ~8 MB of tool output.
    setup.run("ses_main", 1_000, 5_000)
    const grown = heap() - warm
    const messages = setup.data.session.message.list("ses_main")
    console.log(
      `window: ${messages.length} messages, ${messages.flatMap((item) => (item.type === "assistant" ? item.content : [])).length} parts retained of ${setup.transcript("ses_main").length} messages; heap change over the last 4,000 steps: ${(grown / 1024 / 1024).toFixed(1)} MiB`,
    )
    expect(messages.length).toBeLessThanOrEqual(400)
    expect(messages.map((item) => item.id)).toEqual(
      setup
        .transcript("ses_main")
        .slice(-messages.length)
        .map((item) => item.id),
    )
    expect(grown).toBeLessThan(8 * 1024 * 1024)
    expect(setup.data.session.message.list("ses_foreign")).toEqual([])
    expect(setup.data.session.message.more("ses_main")).toBe(true)
  } finally {
    setup.dispose()
  }
}, 60_000)

test("a held transcript keeps its older messages, and scrolling up re-reads the trimmed span", async () => {
  const setup = fixture(10)
  try {
    await setup.data.session.message.sync("ses_main")
    setup.run("ses_main", 0, 25)
    expect(setup.data.session.message.list("ses_main").length).toBeLessThanOrEqual(20)

    const release = setup.data.session.message.hold("ses_main")
    setup.run("ses_main", 25, 60)
    expect(setup.data.session.message.list("ses_main").length).toBeGreaterThan(20)
    release()
    expect(setup.data.session.message.list("ses_main")).toHaveLength(10)

    await setup.data.session.message.loadMore("ses_main")
    const ids = setup.data.session.message.list("ses_main").map((item) => item.id)
    expect(ids.length).toBeGreaterThan(10)
    expect(ids).toEqual(
      setup
        .transcript("ses_main")
        .slice(-ids.length)
        .map((item) => item.id),
    )
    await setup.data.session.message.loadMore("ses_main", { all: true })
    expect(setup.data.session.message.list("ses_main").map((item) => item.id)).toEqual(
      setup.transcript("ses_main").map((item) => item.id),
    )
    expect(setup.data.session.message.more("ses_main")).toBe(false)
  } finally {
    setup.dispose()
  }
})

function fixture(messageWindow?: number) {
  // The server keeps step indexes and rebuilds pages on read, so the heap measures the client.
  const steps = new Map<string, number[]>()
  const indexes = (sessionID: string) => {
    const existing = steps.get(sessionID)
    if (existing) return existing
    const created: number[] = []
    steps.set(sessionID, created)
    return created
  }
  const transcript = (sessionID: string) => indexes(sessionID).map((index) => assistant(sessionID, index))
  const listeners = new Set<Parameters<CreateDataInput["event"]["listen"]>[0]>()
  const api = Supercode.make({
    baseUrl: "http://supercode.local",
    fetch: async (input, init) => {
      const url = new URL((input instanceof Request ? input : new Request(input, init)).url)
      const sessionID = url.pathname.split("/")[3] ?? ""
      if (url.pathname.endsWith("/message")) {
        // Pages run newest first; a cursor is the index where the previous page stopped.
        const messages = indexes(sessionID)
        const cursor = url.searchParams.get("cursor")
        const end = cursor === null ? messages.length : Number(cursor)
        const start = Math.max(0, end - Number(url.searchParams.get("limit") ?? 50))
        return Response.json({
          data: messages
            .slice(start, end)
            .toReversed()
            .map((index) => assistant(sessionID, index)),
          cursor: start > 0 ? { next: String(start) } : {},
        })
      }
      if (url.pathname === `/api/session/${sessionID}`) return Response.json({ data: info(sessionID) })
      return Response.json({ data: [] })
    },
  })
  const root = createRoot((dispose) => ({
    dispose,
    data: createData({
      api: () => api,
      directory: "/project",
      messageWindow,
      event: {
        on: () => () => {},
        listen(handler) {
          listeners.add(handler)
          return () => listeners.delete(handler)
        },
      },
    }),
  }))
  root.data.session.remember(info("ses_main"))
  let seq = 0
  const emit = (details: SupercodeEvent) => listeners.forEach((listener) => listener({ name: details.type, details }))
  const durable = (sessionID: string) => ({ aggregateID: sessionID, seq: ++seq, version: 1 as const })

  function step(sessionID: string, index: number) {
    const { assistantMessageID, chunks, text, output, call, input } = content(sessionID, index)
    const base = { sessionID, assistantMessageID }
    emit({
      id: `evt_${index}_started`,
      created: index,
      type: "session.step.started",
      durable: durable(sessionID),
      data: { ...base, agent: "build", model, started: index },
    })
    emit({
      id: `evt_${index}_text`,
      created: index,
      type: "session.text.started",
      durable: durable(sessionID),
      data: { ...base, ordinal: 0 },
    })
    chunks.forEach((delta, chunk) =>
      emit({
        id: `evt_${index}_delta_${chunk}`,
        created: index,
        type: "session.text.delta",
        data: { ...base, ordinal: 0, delta },
      }),
    )
    emit({
      id: `evt_${index}_text_ended`,
      created: index,
      type: "session.text.ended",
      durable: durable(sessionID),
      data: { ...base, ordinal: 0, text },
    })
    emit({
      id: `evt_${index}_tool`,
      created: index,
      type: "session.tool.input.started",
      durable: durable(sessionID),
      data: { ...base, id: call, name: "read" },
    })
    emit({
      id: `evt_${index}_called`,
      created: index,
      type: "session.tool.called",
      durable: durable(sessionID),
      data: { ...base, id: call, input, executed: true },
    })
    emit({
      id: `evt_${index}_success`,
      created: index,
      type: "session.tool.success",
      durable: { ...durable(sessionID), version: 2 },
      data: { ...base, id: call, content: [{ type: "text", text: output }], metadata: {}, executed: true },
    })
    emit({
      id: `evt_${index}_ended`,
      created: index,
      type: "session.step.ended",
      durable: durable(sessionID),
      data: { ...base, finish: "tool-calls", cost: 0, tokens },
    })
    indexes(sessionID).push(index)
  }

  return {
    data: root.data,
    dispose: root.dispose,
    transcript,
    run(sessionID: string, from: number, to: number) {
      for (let index = from; index < to; index++) {
        step(sessionID, index)
        // Another TUI's session streams on the same server feed.
        if (sessionID === "ses_main" && index % 10 === 0) step("ses_foreign", index)
      }
    },
  }
}

function content(sessionID: string, index: number) {
  const chunks = Array.from({ length: 4 }, (_, chunk) => `step ${index} chunk ${chunk}: ${"words ".repeat(9)}`)
  return {
    assistantMessageID: `msg_${sessionID}_${String(index).padStart(6, "0")}`,
    chunks,
    text: chunks.join(""),
    output: Array.from({ length: 64 }, (_, line) => `${index}:${line} tool output line\n`).join(""),
    call: `call_${sessionID}_${index}`,
    input: { path: `src/file-${index}.ts` },
  }
}

function assistant(sessionID: string, index: number): SessionMessageInfo {
  const step = content(sessionID, index)
  return {
    id: step.assistantMessageID,
    type: "assistant",
    agent: "build",
    model,
    finish: "tool-calls",
    cost: 0,
    tokens,
    time: { created: index, completed: index },
    content: [
      { type: "text", text: step.text },
      {
        type: "tool",
        id: step.call,
        name: "read",
        executed: true,
        time: { created: index, ran: index, completed: index },
        state: { status: "completed", input: step.input, content: [{ type: "text", text: step.output }], metadata: {} },
      },
    ],
  }
}

function info(id: string): SessionInfo {
  return {
    id,
    projectID: "project",
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
    location: { directory: "/project" },
  }
}
