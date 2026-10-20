import { expect, test } from "bun:test"
import type { HarnessLifecycle, SupercodeClient } from "@supercode/client"
import {
  createHarnessRefreshQueue,
  prepareHarnessSubmission,
  submitHarnessText,
} from "../../../src/routes/session/harness-surface"

test("steers a running harness and admits a new run only from a terminal or ready lifecycle", async () => {
  const calls: Array<{
    readonly type: "run" | "steer"
    readonly sessionID: string
    readonly id?: string
    readonly text: string
  }> = []
  const api = {
    run: async (input: { readonly sessionID: string; readonly id?: string; readonly text: string }) => {
      calls.push({ type: "run", ...input })
      return {}
    },
    steer: async (input: { readonly sessionID: string; readonly id?: string; readonly text: string }) => {
      calls.push({ type: "steer", ...input })
      return { accepted: true }
    },
  } as unknown as Pick<SupercodeClient["harness"], "run" | "steer">

  for (const lifecycle of ["ready", "running", "settled"] as const satisfies readonly HarnessLifecycle[]) {
    await submitHarnessText({ api, sessionID: "ses_harness", lifecycle, id: `hrun_${lifecycle}`, text: lifecycle })
  }

  expect(calls).toEqual([
    { type: "run", sessionID: "ses_harness", id: "hrun_ready", text: "ready" },
    { type: "steer", sessionID: "ses_harness", id: "hrun_running", text: "running" },
    { type: "run", sessionID: "ses_harness", id: "hrun_settled", text: "settled" },
  ])
})

test("reuses a pending run submission after a response is lost", () => {
  const submission = prepareHarnessSubmission({
    lifecycle: "ready",
    text: "inspect this branch",
    createRunID: () => "hrun_first",
  })
  const retry = prepareHarnessSubmission({
    pending: submission,
    lifecycle: "running",
    activeRunID: "hrun_other",
    text: "inspect this branch",
    createRunID: () => "hrun_second",
  })

  expect(submission).toEqual({ action: "run", id: "hrun_first", text: "inspect this branch" })
  expect(retry).toBe(submission)
})

test("pins a steer to the current active run and replaces a changed pending prompt", () => {
  const steer = prepareHarnessSubmission({
    lifecycle: "running",
    activeRunID: "hrun_active",
    text: "continue with tests",
  })
  const replacement = prepareHarnessSubmission({
    pending: { action: "run", id: "hrun_old", text: "first request" },
    lifecycle: "ready",
    text: "second request",
    createRunID: () => "hrun_new",
  })

  expect(steer).toEqual({ action: "steer", id: "hrun_active", text: "continue with tests" })
  expect(replacement).toEqual({ action: "run", id: "hrun_new", text: "second request" })
})

test("reports a stale steer instead of treating it as delivered", async () => {
  const api = {
    run: async () => ({}),
    steer: async () => ({ accepted: false }),
  } as unknown as Pick<SupercodeClient["harness"], "run" | "steer">

  await expect(
    submitHarnessText({
      api,
      sessionID: "ses_harness",
      lifecycle: "running",
      action: "steer",
      id: "hrun_stale",
      text: "continue",
    }),
  ).rejects.toThrow("changed before the steer was delivered")
})

test("coalesces harness event refreshes and performs one trailing reconciliation", async () => {
  let finishFirst!: () => void
  const first = new Promise<void>((resolve) => {
    finishFirst = resolve
  })
  let calls = 0
  const refresh = createHarnessRefreshQueue(async () => {
    calls += 1
    if (calls === 1) await first
  })

  const initial = refresh()
  const trailing = refresh()
  expect(calls).toBe(1)

  finishFirst()
  await Promise.all([initial, trailing])
  expect(calls).toBe(2)
})
