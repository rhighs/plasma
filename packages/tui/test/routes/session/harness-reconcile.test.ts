import { expect, test } from "bun:test"
import type { HarnessDetail, HarnessLogEntry, SupercodeClient } from "@supercode/client"
import { reconcileHarness } from "../../../src/routes/session/harness-reconcile"

const sessionID = "ses_harness"

function detail(watermark?: number): HarnessDetail {
  return {
    snapshot: {
      sessionID,
      provider: "codex",
      lifecycle: "running",
      freshness: "fresh",
      ...(watermark === undefined ? {} : { cursor: { sessionID, watermark } }),
      interactions: [],
      work: [],
      transcript: [],
    },
    capability: {
      provider: "codex",
      readiness: { state: "ready", protocol: "codex-app-server" },
      lifecycle: "running",
      freshness: "fresh",
      actions: { submit: true, interrupt: true, respond: false, recover: false, retry: false, newRun: false },
    },
  }
}

test("accepts an atomic detail snapshot after its cursor has no durable replay", async () => {
  const current = detail(4)
  const requests: Array<{ after?: number; limit?: number }> = []
  const api: Pick<SupercodeClient["harness"], "detail" | "log"> = {
    detail: async () => current,
    log: async (input) => {
      requests.push({ after: input.after, limit: input.limit })
      return []
    },
  }

  await expect(reconcileHarness(api, sessionID)).resolves.toBe(current)
  expect(requests).toEqual([{ after: 4, limit: 1 }])
})

test("replaces a snapshot when replay reports a newer durable fact", async () => {
  const initial = detail(4)
  const replacement = detail(5)
  let details = 0
  const api: Pick<SupercodeClient["harness"], "detail" | "log"> = {
    detail: async () => {
      details += 1
      return details === 1 ? initial : replacement
    },
    log: async () => [
      {
        seq: 5,
        eventID: "evt_harness",
        created: 1,
        event: { type: "harness.bound", data: { sessionID, provider: "codex" } },
      } satisfies HarnessLogEntry,
    ],
  }

  await expect(reconcileHarness(api, sessionID)).resolves.toBe(replacement)
  expect(details).toBe(2)
})

test("replaces a snapshot when its replay cursor has expired", async () => {
  const initial = detail(4)
  const replacement = detail(8)
  let details = 0
  const api: Pick<SupercodeClient["harness"], "detail" | "log"> = {
    detail: async () => {
      details += 1
      return details === 1 ? initial : replacement
    },
    log: async () => {
      throw Object.assign(new Error("Harness replay cursor expired"), { _tag: "InvalidCursorError" })
    },
  }

  await expect(reconcileHarness(api, sessionID)).resolves.toBe(replacement)
  expect(details).toBe(2)
})
