import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { SupercodeHarnessCapability } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  refreshServerHarnessCapabilities,
  resetServerHarnessCapabilities,
} from "../../../integrations/harness/providers/supercode/serverHarnessCapabilities"
import {
  isLegacyReadOnlyHarnessSession,
  newSession,
  newSessionForProject,
  retargetSessionToProject,
  type Session,
} from "./session"
import { firstEnabledHarness } from "./models"
import { setProjectDefaultModel, setProjectDefaultProvider, setProjectProviderHidden } from "./projectProviders"

function readyCapability(provider: "claude" | "codex"): SupercodeHarnessCapability {
  return {
    provider,
    readiness: { state: "ready" },
    lifecycle: "ready",
    actions: {
      submit: true,
      interrupt: false,
      respond: false,
      recover: false,
      retry: false,
      newRun: true,
    },
  }
}

async function makeServerHarnessesReady(directory = "/repo/a") {
  await refreshServerHarnessCapabilities(
    {
      harnessCapabilities: async () => [readyCapability("claude"), readyCapability("codex")],
    },
    directory,
  )
}

describe("newSessionForProject", () => {
  beforeEach(async () => {
    resetServerHarnessCapabilities()
    const storage = new Map<string, string>()
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => {
        storage.set(key, value)
      },
    })
    await makeServerHarnessesReady()
  })

  afterEach(() => {
    resetServerHarnessCapabilities()
    vi.unstubAllGlobals()
  })

  it("marks newly created Claude and Codex conversations for server ownership", () => {
    expect(newSession("claude", "/repo/a").serverHarnessProvider).toBe("claude")
    expect(newSession("codex", "/repo/a").serverHarnessProvider).toBe("codex")
    expect(newSession("supercode", "/repo/a").serverHarnessProvider).toBeUndefined()
  })

  it("classifies restored unmarked external records as read-only", () => {
    expect(isLegacyReadOnlyHarnessSession({ harness: "claude" })).toBe(true)
    expect(isLegacyReadOnlyHarnessSession({ harness: "claude", serverHarnessProvider: "codex" })).toBe(true)
    expect(isLegacyReadOnlyHarnessSession({ harness: "codex", serverHarnessProvider: "codex" })).toBe(false)
    expect(isLegacyReadOnlyHarnessSession({ harness: "supercode" })).toBe(false)
  })

  it("keeps a seed provider the project allows", () => {
    const seed = newSession("claude", "/repo/a", "claude:opus-5")
    const session = newSessionForProject(seed, "/repo/a")
    expect(session.harness).toBe("claude")
    expect(session.model).toBe("claude:opus-5")
    expect(session.serverHarnessProvider).toBe("claude")
  })

  it("falls back to an enabled provider when the seed one is disabled", () => {
    setProjectProviderHidden("/repo/a", "claude", true)
    const seed = newSession("claude", "/repo/a", "claude:opus-5")
    const session = newSessionForProject(seed, "/repo/a")
    expect(session.harness).toBe("supercode")
    expect(session.cwd).toBe("/repo/a")
  })

  it("does not carry a seed model across providers", () => {
    setProjectProviderHidden("/repo/a", "claude", true)
    const seed = newSession("claude", "/repo/a", "claude:opus-5")
    const session = newSessionForProject(seed, "/repo/a")
    expect(session.model).not.toBe("claude:opus-5")
  })

  it("uses the project default provider even when the seed one is allowed", () => {
    setProjectDefaultProvider("/repo/a", "codex", "codex:gpt-5.6-sol")
    const seed = newSession("claude", "/repo/a", "claude:opus-5")
    const session = newSessionForProject(seed, "/repo/a")
    expect(session.harness).toBe("codex")
    expect(session.model).toBe("codex:gpt-5.6-sol")
    expect(session.serverHarnessProvider).toBe("codex")
  })

  it("uses readiness for the target project instead of another project's result", async () => {
    resetServerHarnessCapabilities()
    await refreshServerHarnessCapabilities(
      {
        harnessCapabilities: async (directory) =>
          directory === "/repo/a" ? [readyCapability("codex")] : [readyCapability("claude")],
      },
      "/repo/a",
    )
    await refreshServerHarnessCapabilities(
      {
        harnessCapabilities: async (directory) =>
          directory === "/repo/a" ? [readyCapability("codex")] : [readyCapability("claude")],
      },
      "/repo/b",
    )

    expect(firstEnabledHarness("/repo/a", "codex")).toBe("codex")
    expect(firstEnabledHarness("/repo/b", "codex")).toBe("supercode")
    expect(firstEnabledHarness("/repo/b", "claude")).toBe("claude")
  })

  it("applies a project model override to the carried provider", () => {
    setProjectDefaultModel("/repo/a", "claude", "claude:haiku-4.5")
    const seed = newSession("claude", "/repo/a", "claude:opus-5")
    const session = newSessionForProject(seed, "/repo/a")
    expect(session.harness).toBe("claude")
    expect(session.model).toBe("claude:haiku-4.5")
  })
})

describe("retargetSessionToProject", () => {
  beforeEach(async () => {
    resetServerHarnessCapabilities()
    const storage = new Map<string, string>()
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => {
        storage.set(key, value)
      },
    })
    await makeServerHarnessesReady()
  })

  afterEach(() => {
    resetServerHarnessCapabilities()
    vi.unstubAllGlobals()
  })

  it("adopts the project defaults while keeping the session identity", () => {
    setProjectDefaultProvider("/repo/a", "codex", "codex:gpt-5.6-sol")
    const blank = newSession("claude", "~", "claude:opus-5")
    const retargeted = retargetSessionToProject(blank, "/repo/a")
    expect(retargeted.id).toBe(blank.id)
    expect(retargeted.cwd).toBe("/repo/a")
    expect(retargeted.harness).toBe("codex")
    expect(retargeted.model).toBe("codex:gpt-5.6-sol")
    expect(retargeted.serverHarnessProvider).toBe("codex")
  })

  it("keeps the session's provider when the project has no defaults", () => {
    const blank = newSession("claude", "~", "claude:opus-5")
    const retargeted = retargetSessionToProject(blank, "/repo/a")
    expect(retargeted.harness).toBe("claude")
    expect(retargeted.model).toBe("claude:opus-5")
  })

  it("drops provider-bound fields when retargeting changes the harness", () => {
    setProjectDefaultProvider("/repo/a", "codex", "codex:gpt-5.6-sol")
    const blank: Session = {
      ...newSession("claude", "~", "claude:opus-5"),
      providerSessionId: "claude-session",
    }
    const retargeted = retargetSessionToProject(blank, "/repo/a")
    expect(retargeted.harness).toBe("codex")
    expect(retargeted.providerSessionId).toBeUndefined()
  })

  it("keeps the provider session when the project only changes its model", () => {
    setProjectDefaultModel("/repo/a", "claude", "claude:haiku-4.5")
    const blank: Session = {
      ...newSession("claude", "~", "claude:opus-5"),
      providerSessionId: "claude-session",
    }
    const retargeted = retargetSessionToProject(blank, "/repo/a")
    expect(retargeted.harness).toBe("claude")
    expect(retargeted.providerSessionId).toBe("claude-session")
  })
})
