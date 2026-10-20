import { expect, test } from "bun:test"
import type { HarnessCapabilitySnapshot, HarnessProvider, SupercodeClient } from "@supercode/client"
import {
  canCreateHarness,
  createHarnessSession,
  harnessCreateLocation,
} from "../../../src/routes/session/harness-create"

const actions = (newRun: boolean) => ({
  submit: false,
  interrupt: false,
  respond: false,
  recover: false,
  retry: false,
  newRun,
})

function capability(
  provider: HarnessProvider,
  readiness: HarnessCapabilitySnapshot["readiness"],
  newRun = true,
): HarnessCapabilitySnapshot {
  return { provider, readiness, lifecycle: "ready", freshness: "fresh", actions: actions(newRun) }
}

test("offers a new harness session only when the server authorizes it", () => {
  expect(
    canCreateHarness(
      [
        capability("codex", { state: "ready", protocol: "codex-app-server" }),
        capability("claude", { state: "missing" }),
      ],
      "codex",
    ),
  ).toBe(true)
  expect(
    canCreateHarness(
      [
        capability("codex", { state: "incompatible" }),
        capability("claude", { state: "ready", protocol: "claude-stream-json" }),
      ],
      "codex",
    ),
  ).toBe(false)
  expect(
    canCreateHarness([capability("codex", { state: "ready", protocol: "codex-app-server" }, false)], "codex"),
  ).toBe(false)
})

test("uses the normal new-session location policy without sending workspace placement", () => {
  expect(
    harnessCreateLocation({
      mode: "inherit",
      launchDirectory: "C:\\launch",
      current: { directory: "C:\\project", workspaceID: "wrk_private" },
    }),
  ).toEqual({ directory: "C:\\project" })
  expect(
    harnessCreateLocation({ mode: "launch", launchDirectory: "C:\\launch", current: { directory: "C:\\project" } }),
  ).toEqual({
    directory: "C:\\launch",
  })
})

test("creates through the server, synchronizes the session, then navigates", async () => {
  const calls: string[] = []
  let request: { readonly provider: HarnessProvider; readonly location?: { readonly directory: string } } | undefined
  const api: Pick<SupercodeClient["harness"], "create"> = {
    create: async (input) => {
      request = input
      calls.push("create")
      return {
        snapshot: {
          sessionID: "ses_harness",
          provider: "codex",
          lifecycle: "ready",
          freshness: "fresh",
          interactions: [],
          work: [],
          transcript: [],
        },
        capability: capability("codex", { state: "ready", protocol: "codex-app-server" }),
      }
    },
  }

  await expect(
    createHarnessSession({
      api,
      provider: "codex",
      location: { directory: "C:\\project" },
      sync: async (sessionID) => {
        expect(sessionID).toBe("ses_harness")
        calls.push("sync")
      },
      navigate: (sessionID) => {
        expect(sessionID).toBe("ses_harness")
        calls.push("navigate")
      },
    }),
  ).resolves.toBe("ses_harness")

  expect(request).toEqual({ provider: "codex", location: { directory: "C:\\project" } })
  expect(calls).toEqual(["create", "sync", "navigate"])
})
