import { afterEach, describe, expect, it, vi } from "vitest"
import type { SupercodeHarnessCapability } from "./supercodeTransport"
import {
  isServerHarnessReady,
  refreshServerHarnessCapabilities,
  resetServerHarnessCapabilities,
  serverHarnessReadinessHint,
} from "./serverHarnessCapabilities"

function capability(provider: "claude" | "codex", state: SupercodeHarnessCapability["readiness"]["state"]) {
  return {
    provider,
    readiness: state === "ready" ? { state } : { state },
    lifecycle: "ready",
    actions: {
      submit: state === "ready",
      interrupt: false,
      respond: false,
      recover: false,
      retry: false,
      newRun: state === "ready",
    },
  } as SupercodeHarnessCapability
}

afterEach(() => resetServerHarnessCapabilities())

describe("server harness capabilities", () => {
  it("uses the server readiness response without a local default", async () => {
    expect(isServerHarnessReady("codex")).toBe(false)

    const harnessCapabilities = vi.fn(async () => [capability("codex", "ready")])
    await refreshServerHarnessCapabilities(
      {
        harnessCapabilities,
      },
      "/project",
    )

    expect(harnessCapabilities).toHaveBeenCalledWith("/project")
    expect(isServerHarnessReady("codex", "/project")).toBe(true)
    expect(isServerHarnessReady("claude", "/project")).toBe(false)
  })

  it("keeps readiness isolated by directory", async () => {
    const harnessCapabilities = vi
      .fn()
      .mockResolvedValueOnce([capability("codex", "ready")])
      .mockResolvedValueOnce([capability("claude", "ready")])
    const source = { harnessCapabilities }

    await refreshServerHarnessCapabilities(source, "/first")
    expect(isServerHarnessReady("codex", "/first")).toBe(true)
    expect(isServerHarnessReady("claude", "/first")).toBe(false)

    await refreshServerHarnessCapabilities(source, "/second")
    expect(harnessCapabilities).toHaveBeenNthCalledWith(1, "/first")
    expect(harnessCapabilities).toHaveBeenNthCalledWith(2, "/second")
    expect(isServerHarnessReady("codex", "/first")).toBe(true)
    expect(isServerHarnessReady("claude", "/first")).toBe(false)
    expect(isServerHarnessReady("codex", "/second")).toBe(false)
    expect(isServerHarnessReady("claude", "/second")).toBe(true)
    expect(isServerHarnessReady("codex")).toBe(false)
  })

  it("treats a failed server read as unavailable", async () => {
    await refreshServerHarnessCapabilities({
      harnessCapabilities: vi.fn(async () => [capability("claude", "authentication-required")]),
    })
    expect(serverHarnessReadinessHint("claude")).toBe("Authentication is required on the Supercode server")

    await refreshServerHarnessCapabilities({
      harnessCapabilities: vi.fn(async () => {
        throw new Error("offline")
      }),
    })

    expect(isServerHarnessReady("claude")).toBe(false)
    expect(serverHarnessReadinessHint("claude")).toBe("Waiting for the Supercode server to report harness readiness")
  })
})
