import { describe, expect, test } from "bun:test"
import { Schema } from "effect"
import { SessionEvent } from "../src/session-event.js"
import { Task } from "../src/task.js"
import { Workflow } from "../src/workflow.js"

const tokens = { input: 1, output: 2, reasoning: 3, cache: { read: 4, write: 5 } }

const task = (extra: Record<string, unknown> = {}) => ({
  id: "tsk_1",
  title: "Implement",
  parentID: "ses_parent",
  status: "running",
  dependencies: [],
  background: false,
  time: { created: 1, updated: 2 },
  ...extra,
})

describe("Task.Info", () => {
  test("carries joined usage, attempt, stall and wait fields", () => {
    const decoded = Schema.decodeUnknownSync(Task.Info)(
      task({
        sessionID: "ses_child",
        usage: { cost: 0.25, tokens },
        attempt: 2,
        stalled: true,
        stallRestarted: true,
        waitingUntil: 99,
      }),
    )
    expect(Number(decoded.usage?.cost)).toBe(0.25)
    expect(decoded.usage?.tokens).toEqual(tokens)
    expect(decoded.attempt).toBe(2)
    expect(decoded.stalled).toBe(true)
    expect(decoded.stallRestarted).toBe(true)
    expect(decoded.waitingUntil).toBe(99)
    expect(Schema.encodeSync(Task.Info)(decoded)).toMatchObject({
      usage: { cost: 0.25, tokens },
      attempt: 2,
      stalled: true,
      waitingUntil: 99,
    })
  })

  test("omits fields the runtime has not observed", () => {
    const decoded = Schema.decodeUnknownSync(Task.Info)(task())
    expect(decoded).not.toHaveProperty("usage")
    expect(decoded).not.toHaveProperty("attempt")
    expect(decoded).not.toHaveProperty("stalled")
    expect(decoded).not.toHaveProperty("stallRestarted")
    expect(decoded).not.toHaveProperty("waitingUntil")
    expect(Schema.encodeSync(Task.Info)(decoded)).not.toHaveProperty("stalled")
  })

  test("rejects negative attempts and waits", () => {
    expect(() => Schema.decodeUnknownSync(Task.Info)(task({ attempt: -1 }))).toThrow()
    expect(() => Schema.decodeUnknownSync(Task.Info)(task({ waitingUntil: -1 }))).toThrow()
    expect(() => Schema.decodeUnknownSync(Task.Info)(task({ stalled: "yes" }))).toThrow()
  })
})

describe("Workflow.Run projection", () => {
  const run = (extra: Record<string, unknown> = {}) => ({
    id: "wfr_1",
    sessionID: "ses_1",
    workflow: "ultra",
    source: "builtin",
    status: "running",
    time: { created: 1, updated: 2 },
    ...extra,
  })

  test("carries the derived run rollup", () => {
    const decoded = Schema.decodeUnknownSync(Workflow.Run)(
      run({ projection: { agents: 3, tokens: 1200, projectedTokens: 4000 }, waitingUntil: 500 }),
    )
    expect(decoded.projection).toEqual({ agents: 3, tokens: 1200, projectedTokens: 4000 })
    expect(decoded.waitingUntil).toBe(500)
    expect(Schema.encodeSync(Workflow.Run)(decoded)).toMatchObject({
      projection: { agents: 3, tokens: 1200, projectedTokens: 4000 },
      waitingUntil: 500,
    })
  })

  test("keeps the rollup optional for older readers", () => {
    const decoded = Schema.decodeUnknownSync(Workflow.Run)(run())
    expect(decoded).not.toHaveProperty("projection")
    expect(() => Schema.decodeUnknownSync(Workflow.Projection)({ agents: -1, tokens: 0, projectedTokens: 0 })).toThrow()
  })
})

test("retry scheduling distinguishes a provider wait from ordinary backoff", () => {
  const base = {
    sessionID: "ses_1",
    assistantMessageID: "msg_1",
    attempt: 1,
    at: 100,
    error: { type: "provider", message: "slow down" },
  }
  const waited = Schema.decodeUnknownSync(SessionEvent.RetryScheduled.data)({ ...base, waitingUntil: 600 })
  expect(waited.waitingUntil).toBe(600)
  const plain = Schema.decodeUnknownSync(SessionEvent.RetryScheduled.data)(base)
  expect(plain).not.toHaveProperty("waitingUntil")
})
