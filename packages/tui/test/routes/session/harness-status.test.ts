import { expect, test } from "bun:test"
import type { HarnessActions, HarnessCapabilitySnapshot, HarnessSnapshot } from "@supercode/client"
import { harnessPresentation, harnessSessionLabel } from "../../../src/routes/session/harness-status"

const actions: HarnessActions = {
  submit: true,
  interrupt: true,
  respond: true,
  recover: true,
  retry: true,
  newRun: true,
}

const snapshot = (
  input: Partial<Pick<HarnessSnapshot, "provider" | "lifecycle" | "freshness" | "recoveryReason">> = {},
): Pick<HarnessSnapshot, "provider" | "lifecycle" | "freshness" | "recoveryReason"> => ({
  provider: "codex",
  lifecycle: "ready",
  freshness: "fresh",
  ...input,
})

const capability = (input: Partial<HarnessCapabilitySnapshot> = {}): HarnessCapabilitySnapshot => ({
  provider: "codex",
  readiness: { state: "ready", protocol: "codex-app-server" },
  lifecycle: "ready",
  actions,
  freshness: "fresh",
  ...input,
})

test("recovery-required state is explicit and exposes only server-authorized recovery", () => {
  const presentation = harnessPresentation(
    snapshot({ lifecycle: "recovery-required", recoveryReason: "The previous launch exited unexpectedly." }),
    capability({
      lifecycle: "recovery-required",
      actions: { submit: false, interrupt: false, respond: false, recover: true, retry: false, newRun: false },
    }),
  )

  expect(presentation).toMatchObject({
    provider: "Codex",
    lifecycle: "Recovery required",
    detail: "The previous launch exited unexpectedly.",
    tone: "error",
    controls: { recover: true, submit: false, interrupt: false },
  })
})

test("stale or failed reconciliation hides every mutation control", () => {
  const stale = harnessPresentation(snapshot({ lifecycle: "running", freshness: "stale-reconciling" }), capability())
  const failed = harnessPresentation(snapshot({ lifecycle: "running", freshness: "replay-failed" }), capability())

  expect(stale).toMatchObject({ lifecycle: "Refreshing server state", tone: "active" })
  expect(failed).toMatchObject({ lifecycle: "Could not synchronize server state", tone: "error" })
  expect(Object.values(stale.controls)).toEqual([false, false, false, false, false, false])
  expect(Object.values(failed.controls)).toEqual([false, false, false, false, false, false])
})

test("unavailable providers cannot surface controls even if a stale capability says otherwise", () => {
  const presentation = harnessPresentation(
    snapshot(),
    capability({ readiness: { state: "unavailable", reason: "The configured binary is not installed." } }),
  )

  expect(presentation).toMatchObject({
    lifecycle: "Unavailable",
    detail: "The configured binary is not installed.",
    tone: "error",
  })
  expect(Object.values(presentation.controls)).toEqual([false, false, false, false, false, false])
})

test("keeps an admitted active launch operable when current readiness changes", () => {
  const presentation = harnessPresentation(
    snapshot({ lifecycle: "running" }),
    capability({
      lifecycle: "running",
      readiness: { state: "missing" },
      actions: { submit: false, interrupt: true, respond: false, recover: false, retry: false, newRun: false },
    }),
  )

  expect(presentation).toMatchObject({
    lifecycle: "Running",
    tone: "active",
    controls: { interrupt: true, submit: false, respond: false },
  })
})

test("renders failed server probes as errors instead of a neutral ready state", () => {
  expect(harnessPresentation(snapshot(), capability({ readiness: { state: "missing" } }))).toMatchObject({
    lifecycle: "Provider not installed",
    tone: "error",
  })
  expect(harnessPresentation(snapshot(), capability({ readiness: { state: "unusable" } }))).toMatchObject({
    lifecycle: "Could not start provider",
    tone: "error",
  })
  expect(harnessPresentation(snapshot(), capability({ readiness: { state: "incompatible" } }))).toMatchObject({
    lifecycle: "Unsupported provider protocol",
    tone: "error",
  })
})

test("session list tags only confirmed harness sessions", () => {
  expect(harnessSessionLabel({ executionKind: "harness", harness: { provider: "claude" } })).toBe("claude code")
  expect(harnessSessionLabel({ executionKind: "harness" })).toBe("harness")
  expect(harnessSessionLabel({ executionKind: "native", harness: { provider: "codex" } })).toBeUndefined()
})
