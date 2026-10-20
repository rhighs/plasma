import { expect, test } from "bun:test"
import type { HarnessLifecycle, SupercodeClient } from "@supercode/client"
import { submitHarnessText } from "../../../src/routes/session/harness-surface"

test("steers a running harness and admits a new run only from a terminal or ready lifecycle", async () => {
  const calls: Array<{ readonly type: "run" | "steer"; readonly sessionID: string; readonly text: string }> = []
  const api = {
    run: async (input: { readonly sessionID: string; readonly text: string }) => {
      calls.push({ type: "run", ...input })
      return {}
    },
    steer: async (input: { readonly sessionID: string; readonly text: string }) => {
      calls.push({ type: "steer", ...input })
      return true
    },
  } as unknown as Pick<SupercodeClient["harness"], "run" | "steer">

  for (const lifecycle of ["ready", "running", "settled"] as const satisfies readonly HarnessLifecycle[]) {
    await submitHarnessText({ api, sessionID: "ses_harness", lifecycle, text: lifecycle })
  }

  expect(calls).toEqual([
    { type: "run", sessionID: "ses_harness", text: "ready" },
    { type: "steer", sessionID: "ses_harness", text: "running" },
    { type: "run", sessionID: "ses_harness", text: "settled" },
  ])
})
